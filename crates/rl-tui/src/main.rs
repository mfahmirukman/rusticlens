mod actions;
mod app;
mod clipboard;
mod theme;
mod ui;

use std::io::{self, stdout, Write};
use std::panic;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, DisableFocusChange, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
    },
    execute,
    style::ResetColor,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};
use tracing_subscriber::EnvFilter;

use app::{DetailTab, ExternalRequest, Overlay, SettingsCursor, TuiApp, ViewMode};

/// Set when we enabled mouse tracking — restore always clears modes regardless.
static MOUSE_ENABLED: AtomicBool = AtomicBool::new(false);
static RESTORING: AtomicBool = AtomicBool::new(false);
/// `--editor` override (e.g. `zed --wait`). Set once at startup; `None` = use
/// `$VISUAL` / `$EDITOR` / `vi`.
static EDITOR_OVERRIDE: OnceLock<Option<String>> = OnceLock::new();

struct InteractiveExecRequest {
    started: std::sync::mpsc::SyncSender<()>,
    finished: std::sync::mpsc::Receiver<()>,
}

struct InteractiveExecDone {
    done: Option<std::sync::mpsc::SyncSender<()>>,
}

impl Drop for InteractiveExecDone {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

/// Hook installed into rl-core so background exec-plugin prompts can suspend
/// the TUI and inherit the terminal. The background task blocks until the main
/// loop enters `suspend_for_command`, then resumes after the guard is dropped.
fn make_interactive_exec_hook(
    main_thread: std::thread::ThreadId,
) -> (
    std::sync::Arc<dyn Fn() -> rl_core::config::InteractiveExecGuard + Send + Sync>,
    std::sync::mpsc::Receiver<InteractiveExecRequest>,
) {
    let (tx, rx) = std::sync::mpsc::channel::<InteractiveExecRequest>();
    let hook = std::sync::Arc::new(move || {
        if std::thread::current().id() == main_thread {
            return Box::new(()) as rl_core::config::InteractiveExecGuard;
        }
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(0);
        let (finished_tx, finished_rx) = std::sync::mpsc::sync_channel(0);
        if tx
            .send(InteractiveExecRequest {
                started: started_tx,
                finished: finished_rx,
            })
            .is_err()
            || started_rx.recv().is_err()
        {
            return Box::new(()) as rl_core::config::InteractiveExecGuard;
        }
        Box::new(InteractiveExecDone {
            done: Some(finished_tx),
        }) as rl_core::config::InteractiveExecGuard
    });
    (hook, rx)
}

fn suspend_for_interactive_exec(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    req: InteractiveExecRequest,
) -> io::Result<()> {
    suspend_for_command(terminal, || {
        let _ = writeln!(
            io::stderr(),
            "rusticlens: waiting for interactive kube exec credential plugin..."
        );
        let _ = req.started.send(());
        let _ = req.finished.recv();
    })
}

/// CSI for click / drag / wheel only. Intentionally skips `?1003` (any-event / hover
/// motion): crossterm's EnableMouseCapture turns that on, and if disable fails the
/// shell gets flooded with SGR reports like `65;37;36M`.
const MOUSE_ENABLE: &[u8] = b"\x1b[?1000h\x1b[?1002h\x1b[?1006h";
/// Full disable set — include every mode we or crossterm might have enabled.
const MOUSE_DISABLE: &[u8] =
    b"\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1015l\x1b[?1001l\x1b[?1004l\x1b[?2004l";

#[tokio::main(worker_threads = 2)]
async fn main() -> io::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("rusticlens-tui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if std::env::args().any(|a| a == "--doctor") {
        return run_doctor().await;
    }
    if std::env::args().any(|a| a == "--check-update") {
        return run_check_update().await;
    }

    // `--editor CMD` overrides `$VISUAL`/`$EDITOR` for apply/edit YAML. Supports
    // both `--editor "zed --wait"` and `--editor=zed`. When set, also persist to
    // `settings.json` so future launches read it without the flag.
    let editor_override = parse_editor_arg(std::env::args().collect());
    if let Some(cmd) = &editor_override {
        let mut settings = rl_core::load_settings();
        settings.editor = Some(cmd.clone());
        let _ = rl_core::save_settings(&settings);
    }
    let _ = EDITOR_OVERRIDE.set(editor_override);

    init_tui_tracing();

    rl_core::ensure_plugins_dir();
    rl_core::write_example_manifest_if_missing();

    let mouse = mouse_wanted();

    // Signals skip Rust Drop — restore modes before exit. `ctrlc` only catches SIGINT;
    // `kill <pid>` is SIGTERM and was leaving mouse tracking on (SGR junk in the shell).
    install_fatal_signal_handlers();

    enable_raw_mode()?;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    if mouse {
        enable_mouse_tracking()?;
        // Survives SIGKILL / hard kills where this process cannot run restore_terminal.
        spawn_mouse_cleanup_watchdog();
    }
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).inspect_err(|_| restore_terminal())?;

    // Always restore termios / mouse / alt-screen — including on panic and early returns.
    let original_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        write_crash_log(info);
        restore_terminal();
        original_hook(info);
    }));
    let _terminal_guard = TerminalRestoreGuard;

    let mut app = TuiApp::new();
    // First-run editor picker: only when no flag persisted one and settings has none.
    let flag_set = EDITOR_OVERRIDE.get().and_then(|o| o.clone()).is_some();
    if app.editor.is_none() && !flag_set {
        app.show_editor_picker();
    }
    let (interactive_hook, interactive_exec_rx) =
        make_interactive_exec_hook(std::thread::current().id());
    rl_core::config::set_interactive_exec_hook(move || interactive_hook());
    let result = run(&mut terminal, &mut app, interactive_exec_rx).await;

    if let Some(manager) = app.manager.clone() {
        if let Ok(guard) = manager.try_read() {
            guard.notify_disconnected();
        }
    }
    for (_, session) in app.port_forwards.drain() {
        session.stop();
    }

    // Restore before Terminal Drop / runtime teardown.
    drop(_terminal_guard);
    let _ = terminal.show_cursor();
    // Final belt-and-suspenders after Terminal is about to drop.
    restore_terminal();
    result
}

/// `--doctor`: print local environment/diagnostic information without connecting.
async fn run_doctor() -> io::Result<()> {
    println!(
        "rusticlens-tui {} — environment diagnostics\n",
        env!("CARGO_PKG_VERSION")
    );
    println!("OS: {}/{}", std::env::consts::OS, std::env::consts::ARCH);
    println!(
        "TERM: {}",
        std::env::var("TERM").unwrap_or_else(|_| "(unset)".into())
    );
    println!(
        "SSH: {}",
        if std::env::var_os("SSH_CONNECTION").is_some() {
            "yes"
        } else {
            "no"
        }
    );
    println!(
        "DISPLAY: {}",
        std::env::var("DISPLAY").unwrap_or_else(|_| "(unset)".into())
    );
    println!(
        "WAYLAND_DISPLAY: {}",
        std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "(unset)".into())
    );
    println!();
    for (bin, args) in [
        ("kubectl", &["version", "--client"][..]),
        ("wl-copy", &["--version"][..]),
        ("xclip", &["-version"][..]),
        ("xsel", &["--version"][..]),
        ("tmux", &["-V"][..]),
    ] {
        print_tool(bin, args);
    }
    println!();
    match rl_core::ClusterManager::list_contexts().await {
        Ok(contexts) => {
            println!("kubeconfig contexts: {}", contexts.len());
            for context in contexts.iter().take(20) {
                println!("  - {context}");
            }
            if contexts.len() > 20 {
                println!("  … {} more", contexts.len() - 20);
            }
        }
        Err(err) => println!("kubeconfig: ERROR: {}", err.user_message()),
    }
    println!();
    println!("Metrics-server/RBAC checks need a live cluster; --doctor does not connect.");
    Ok(())
}

fn print_tool(bin: &str, args: &[&str]) {
    match Command::new(bin)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => println!("{bin}: ok"),
        Ok(status) => println!("{bin}: found (exit {status})"),
        Err(_) => println!("{bin}: not found"),
    }
}

/// `--check-update`: compare the installed version with the latest GitHub release.
async fn run_check_update() -> io::Result<()> {
    println!("rusticlens-tui {}", env!("CARGO_PKG_VERSION"));
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "https://api.github.com/repos/mfahmirukman/rusticlens/releases/latest",
        ])
        .output();
    match output {
        Ok(out) if out.status.success() => {
            let body = String::from_utf8_lossy(&out.stdout);
            let latest = body
                .split("\"tag_name\":\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("")
                .trim_start_matches('v');
            if latest.is_empty() {
                println!("Could not parse the latest release tag.");
            } else if latest == env!("CARGO_PKG_VERSION") {
                println!("Up to date (v{latest}).");
            } else {
                println!(
                    "Update available: v{latest} (installed v{}).",
                    env!("CARGO_PKG_VERSION")
                );
                println!(
                    "Upgrade: curl -fsSL https://raw.githubusercontent.com/mfahmirukman/rusticlens/develop/scripts/install.sh | bash"
                );
            }
        }
        _ => {
            println!("Could not reach GitHub (curl missing or offline).");
            println!("Upgrade manually with scripts/install.sh.");
        }
    }
    Ok(())
}

fn mouse_wanted() -> bool {
    // Default ON — restore + kill-watchdog clear tracking on quit/kill. Opt out for flaky TERM.
    if std::env::args().any(|a| a == "--no-mouse") {
        return false;
    }
    if std::env::args().any(|a| a == "--mouse") {
        return true;
    }
    if matches!(
        std::env::var("RUSTICLENS_NO_MOUSE").as_deref(),
        Ok("1" | "true" | "TRUE" | "yes" | "YES")
    ) {
        return false;
    }
    !matches!(
        std::env::var("RUSTICLENS_MOUSE").as_deref(),
        Ok("0" | "false" | "FALSE" | "no" | "NO")
    )
}

/// Restore the tty on SIGINT / SIGTERM / SIGHUP. Runs on a dedicated thread so cleanup
/// need not be async-signal-safe (unlike a raw `signal()` handler).
fn install_fatal_signal_handlers() {
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
        use signal_hook::iterator::Signals;

        let Ok(mut signals) = Signals::new([SIGINT, SIGTERM, SIGHUP]) else {
            return;
        };
        std::thread::Builder::new()
            .name("rl-tui-signals".into())
            .spawn(move || {
                if let Some(sig) = signals.forever().next() {
                    restore_terminal();
                    let code = if sig == SIGINT { 130 } else { 143 };
                    // exit skips remaining destructors — restore_terminal already ran.
                    std::process::exit(code);
                }
            })
            .ok();
    }
    #[cfg(not(unix))]
    {
        let _ = ctrlc::set_handler(|| {
            restore_terminal();
            std::process::exit(130);
        });
    }
}

/// Separate process that waits for this PID to disappear, then disables mouse tracking
/// on `/dev/tty`. Covers `kill -9` and any path where we never get to run Rust cleanup.
fn spawn_mouse_cleanup_watchdog() {
    #[cfg(unix)]
    {
        let parent = std::process::id();
        // POSIX sh: poll until parent is gone, then emit disable CSI twice (some emulators
        // ignore the first burst if the dying process still held the tty).
        let script = format!(
            "while kill -0 {parent} 2>/dev/null; do sleep 0.5; done; \
             printf '\\033[?1006l\\033[?1003l\\033[?1002l\\033[?1000l\\033[?1015l\\033[?1001l' >/dev/tty 2>/dev/null; \
             sleep 0.05; \
             printf '\\033[?1006l\\033[?1003l\\033[?1002l\\033[?1000l\\033[?1015l\\033[?1001l' >/dev/tty 2>/dev/null"
        );
        let _ = Command::new("sh")
            .args(["-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(not(unix))]
    {
        let _ = ctrlc::set_handler(|| {
            restore_terminal();
            std::process::exit(130);
        });
    }
}

fn enable_mouse_tracking() -> io::Result<()> {
    write_all_tty_channels(MOUSE_ENABLE)?;
    MOUSE_ENABLED.store(true, Ordering::SeqCst);
    Ok(())
}

fn disable_mouse_tracking() {
    // Always emit disables — even if we never enabled — so a previous crashed TUI
    // or crossterm 1003 left over from an older build gets cleared.
    let _ = write_all_tty_channels(MOUSE_DISABLE);
    MOUSE_ENABLED.store(false, Ordering::SeqCst);
}

/// Ensures mouse tracking / raw mode / alt-screen are cleared even if cleanup is skipped.
struct TerminalRestoreGuard;

impl Drop for TerminalRestoreGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn restore_terminal() {
    // Avoid re-entrant restore from panic-during-restore.
    if RESTORING.swap(true, Ordering::SeqCst) {
        return;
    }

    // CRITICAL ORDER: disable mouse *before* leaving raw mode. If raw mode is cleared
    // first, in-flight SGR mouse reports (`\x1b[<…M`) land in the shell as phantom typing.
    disable_mouse_tracking();
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        DisableFocusChange,
        PopKeyboardEnhancementFlags,
    );
    let _ = io::stdout().flush();

    // Keep draining until quiet — terminals can keep flushing reports after disable CSI.
    drain_until_quiet(Duration::from_millis(40), Duration::from_millis(200));

    let _ = execute!(io::stdout(), LeaveAlternateScreen, ResetColor, Show);
    let _ = io::stdout().flush();
    let _ = write_all_tty_channels(b"\x1b[?1049l\x1b[0m\x1b[?25h");

    disable_mouse_tracking();
    let _ = disable_raw_mode();

    // Re-assert mouse off after cooked mode + flush kernel input. Some emulators only
    // drop private modes once the process has released raw mode / alt-screen.
    disable_mouse_tracking();
    flush_tty_input();
    drain_os_tty_input();
    std::thread::sleep(Duration::from_millis(40));
    disable_mouse_tracking();
    flush_tty_input();
    drain_os_tty_input();

    RESTORING.store(false, Ordering::SeqCst);
}

fn drain_until_quiet(quiet_for: Duration, max_wait: Duration) {
    let start = Instant::now();
    let mut last_event = Instant::now();
    loop {
        let mut saw = false;
        while event::poll(Duration::from_millis(0)).unwrap_or(false) {
            let _ = event::read();
            saw = true;
        }
        if saw {
            last_event = Instant::now();
        }
        if last_event.elapsed() >= quiet_for || start.elapsed() >= max_wait {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Write CSI to stdout, /dev/tty, and raw STDOUT_FILENO so at least one path reaches
/// the emulator (stdout may be locked by CrosstermBackend during teardown).
fn write_all_tty_channels(bytes: &[u8]) -> io::Result<()> {
    let _ = io::stdout().write_all(bytes);
    let _ = io::stdout().flush();

    #[cfg(unix)]
    {
        if let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty") {
            let _ = tty.write_all(bytes);
            let _ = tty.flush();
        }
        // SAFETY: best-effort unbuffered write to the process stdout fd.
        unsafe {
            let _ = libc::write(
                libc::STDOUT_FILENO,
                bytes.as_ptr() as *const libc::c_void,
                bytes.len(),
            );
        }
    }
    Ok(())
}

fn flush_tty_input() {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        if let Ok(tty) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
        {
            // SAFETY: TCIFLUSH discards unread input on our controlling tty.
            unsafe {
                let _ = libc::tcflush(tty.as_raw_fd(), libc::TCIFLUSH);
            }
        }
        unsafe {
            let _ = libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
        }
    }
}

fn drain_os_tty_input() {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::fd::AsRawFd;

        let Ok(mut tty) = std::fs::OpenOptions::new()
            .read(true)
            .write(false)
            .open("/dev/tty")
        else {
            return;
        };
        let fd = tty.as_raw_fd();
        // SAFETY: setting O_NONBLOCK on our /dev/tty fd so read returns immediately.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        let mut buf = [0u8; 4096];
        for _ in 0..64 {
            match tty.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }
}

/// Append panic details to the cache dir so a crash after leaving the alternate
/// screen is still diagnosable.
fn write_crash_log(info: &std::panic::PanicHookInfo<'_>) {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("rusticlens");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("crash.log"))
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "=== unix {ts} ===\n{info}\n");
    }
}

/// Route tracing to a log file — never to the tty (that garbles the ratatui frame).
fn init_tui_tracing() {
    let log_path = {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache"))
            })
            .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
        let dir = base.join("rusticlens");
        let _ = std::fs::create_dir_all(&dir);
        dir.join("tui.log")
    };

    // Keep the log bounded: rotate once past 5 MiB.
    const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
    if std::fs::metadata(&log_path)
        .map(|m| m.len() > MAX_LOG_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&log_path, log_path.with_extension("log.1"));
    }

    let file = match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(_) => return,
    };

    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .try_init();
}

async fn run(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut TuiApp,
    interactive_exec: std::sync::mpsc::Receiver<InteractiveExecRequest>,
) -> io::Result<()> {
    let mut last_click: Option<(u16, u16, Instant)> = None;

    loop {
        app.kickoff_connect_if_needed();
        while let Ok(req) = interactive_exec.try_recv() {
            suspend_for_interactive_exec(terminal, req)?;
        }

        // Drain input before slow connect apply/network so `q` always works.
        let mut should_quit = false;
        while event::poll(Duration::from_millis(0))? {
            match event::read()? {
                Event::Key(key)
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                {
                    if wants_global_quit(app, key) {
                        should_quit = true;
                        break;
                    }
                    if handle_key(app, key).await {
                        should_quit = true;
                        break;
                    }
                }
                Event::Key(_) => {}
                Event::Resize(_, _) => {
                    terminal.clear()?;
                }
                Event::Mouse(mouse) => handle_mouse(app, mouse, &mut last_click),
                _ => {}
            }
        }
        if should_quit {
            app.cancel_connect();
            break;
        }

        app.poll_connect().await;
        app.poll_pending_op().await;
        app.flush_pending_log_open().await;

        if let Some(req) = app.pending_external.take() {
            handle_external(terminal, app, req).await?;
        }

        app.poll_log_lines();

        terminal.draw(|frame| ui::draw(frame, app))?;

        // Idle wait — keep the period short so quit stays snappy while Connecting.
        if event::poll(Duration::from_millis(50))? {
            match event::read()? {
                Event::Key(key)
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                {
                    if wants_global_quit(app, key) || handle_key(app, key).await {
                        app.cancel_connect();
                        break;
                    }
                }
                Event::Key(_) => {}
                Event::Resize(_, _) => {
                    terminal.clear()?;
                }
                Event::Mouse(mouse) => handle_mouse(app, mouse, &mut last_click),
                _ => {}
            }
        }

        if app.is_connected() && !app.log_view_open() {
            app.poll_snapshots();
        }
        app.poll_notifications();
        app.poll_port_forward_health();

        app.poll_kind_load().await;
        app.poll_pending_op().await;
    }
    Ok(())
}

fn wants_global_quit(app: &TuiApp, key: KeyEvent) -> bool {
    // Overlays / log / search own `q` (close view), and logs use Ctrl+C for yank.
    if app.log_view_open() || app.detail_search_active() || app.search_mode || app.overlay_open() {
        return false;
    }
    matches!(key.code, KeyCode::Char('q') | KeyCode::Char('Q'))
        || (key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C')))
}

async fn handle_external(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut TuiApp,
    req: ExternalRequest,
) -> io::Result<()> {
    match req {
        ExternalRequest::ApplyYaml => {
            let yaml = suspend_for_editor(terminal, "# Enter YAML to apply\n")?;
            if yaml.trim().is_empty() || yaml.trim() == "# Enter YAML to apply" {
                app.status_message = "Apply cancelled.".into();
                return Ok(());
            }
            // Re-show the TUI immediately so the screen isn't black during the
            // server-side apply (a network call that can take 100ms+).
            app.status_message = "Applying…".into();
            terminal.draw(|frame| ui::draw(frame, app))?;
            if let Some(manager) = app.manager.clone() {
                match manager.read().await.apply_yaml(&yaml).await {
                    Ok(names) => {
                        app.status_message = format!("Applied: {}", names.join(", "));
                        app.error_message = None;
                        app.reload_rows().await;
                    }
                    Err(err) => app.error_message = Some(err.user_message()),
                }
            }
        }
        ExternalRequest::EditYaml { name } => {
            let Some(manager) = app.manager.clone() else {
                return Ok(());
            };
            let initial = match manager
                .read()
                .await
                .resource_yaml(app.active_kind, &name)
                .await
            {
                Ok(yaml) => yaml,
                Err(err) => {
                    app.error_message = Some(err.user_message());
                    return Ok(());
                }
            };
            let yaml = suspend_for_editor(terminal, &initial)?;
            if yaml.trim().is_empty() {
                app.status_message = "Edit cancelled.".into();
                return Ok(());
            }
            // Re-show the TUI immediately so the screen isn't black during the apply.
            app.status_message = "Applying edit…".into();
            terminal.draw(|frame| ui::draw(frame, app))?;
            if let Some(manager) = app.manager.clone() {
                match manager.read().await.apply_yaml(&yaml).await {
                    Ok(names) => {
                        app.status_message = format!("Applied edit: {}", names.join(", "));
                        app.error_message = None;
                        app.reload_rows().await;
                    }
                    Err(err) => app.error_message = Some(err.user_message()),
                }
            }
        }
        ExternalRequest::ExecShell { name, container } => {
            let context = if app.active_context.is_empty() {
                let Some(manager) = app.manager.clone() else {
                    return Ok(());
                };
                let guard = manager.read().await;
                guard.context().to_string()
            } else {
                app.active_context.clone()
            };
            let namespace = if app.active_namespace.is_empty() {
                let Some(manager) = app.manager.clone() else {
                    return Ok(());
                };
                let guard = manager.read().await;
                guard.namespace().to_string()
            } else {
                app.active_namespace.clone()
            };
            let name = name.clone();
            let container = container.clone();

            // Capture result so failures are visible after the alternate screen returns.
            let mut result: Result<(), String> = Ok(());
            suspend_for_command(terminal, || {
                result =
                    run_kubectl_exec_in_place(&context, &namespace, &name, container.as_deref());
            })?;

            match result {
                Ok(()) => {
                    app.status_message = format!("Returned from exec on {name}");
                    app.error_message = None;
                }
                Err(err) => {
                    app.error_message = Some(err);
                    app.status_message = format!("Exec failed for {name}");
                }
            }
        }
    }
    Ok(())
}

/// Parse `--editor` / `--editor=` from the argv list, returning the editor command
/// string (e.g. `"zed --wait"`) if present. Missing or empty value → `None`.
fn parse_editor_arg(args: Vec<String>) -> Option<String> {
    let mut iter = args.into_iter();
    while let Some(a) = iter.next() {
        if a == "--editor" {
            return iter.next().filter(|s| !s.is_empty());
        }
        if let Some(rest) = a.strip_prefix("--editor=") {
            return if rest.is_empty() {
                None
            } else {
                Some(rest.into())
            };
        }
    }
    None
}

#[test]
fn editor_arg_parsing() {
    let args: Vec<String> = ["rusticlens-tui", "--editor", "zed --wait"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(parse_editor_arg(args), Some("zed --wait".into()));

    let args: Vec<String> = ["rusticlens-tui", "--editor=code"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(parse_editor_arg(args), Some("code".into()));

    let args: Vec<String> = ["rusticlens-tui"].iter().map(|s| s.to_string()).collect();
    assert_eq!(parse_editor_arg(args), None);
}

fn suspend_for_editor(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    initial: &str,
) -> io::Result<String> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let editor = EDITOR_OVERRIDE
        .get()
        .and_then(|o| o.clone())
        .or_else(|| rl_core::load_settings().editor)
        .or_else(|| std::env::var("VISUAL").ok())
        .or_else(|| std::env::var("EDITOR").ok())
        .unwrap_or_else(|| "vi".into());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("rusticlens-edit-{stamp}.yaml"));
    write_private_file(&path, initial.as_bytes())?;

    // Split `editor` into program + args so values like `zed --wait` spawn correctly.
    // Simple whitespace split: editor commands don't need shell quoting here.
    let mut parts = editor.split_whitespace();
    let program = parts.next().unwrap_or("vi");
    let editor_args: Vec<&str> = parts.collect();

    suspend_for_command(terminal, || {
        let status = Command::new(program).args(&editor_args).arg(&path).status();
        if let Err(err) = status {
            let _ = writeln!(io::stderr(), "editor failed: {err}");
        }
    })?;

    // Propagate a read failure instead of silently applying an empty document.
    let content = fs::read_to_string(&path);
    let _ = fs::remove_file(&path);
    content
}

/// Create a temp file readable only by the owner (manifests may contain Secrets).
fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn suspend_for_command<F>(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    f: F,
) -> io::Result<()>
where
    F: FnOnce(),
{
    // Same order as restore_terminal: kill mouse tracking before leaving raw mode.
    let had_mouse = MOUSE_ENABLED.load(Ordering::SeqCst);
    disable_mouse_tracking();
    execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        DisableFocusChange
    )?;
    let _ = terminal.backend_mut().flush();
    drain_until_quiet(Duration::from_millis(30), Duration::from_millis(120));

    execute!(terminal.backend_mut(), LeaveAlternateScreen, Show)?;
    disable_raw_mode()?;
    drain_os_tty_input();

    struct ReenterTui<'a> {
        terminal: &'a mut Terminal<CrosstermBackend<io::Stdout>>,
        had_mouse: bool,
    }
    impl Drop for ReenterTui<'_> {
        fn drop(&mut self) {
            drain_os_tty_input();
            let _ = enable_raw_mode();
            let _ = execute!(self.terminal.backend_mut(), EnterAlternateScreen);
            if self.had_mouse {
                let _ = enable_mouse_tracking();
            }
            let _ = self.terminal.hide_cursor();
            let _ = self.terminal.clear();
        }
    }

    // Always re-enter TUI modes, even if the child panics or leaves termios messy.
    let _reenter = ReenterTui {
        terminal,
        had_mouse,
    };
    f();
    Ok(())
}

/// Run `kubectl exec -it` in the current TTY using the active rusticlens context.
fn run_kubectl_exec_in_place(
    context: &str,
    namespace: &str,
    pod_name: &str,
    container: Option<&str>,
) -> Result<(), String> {
    let mut args = vec![
        "exec".to_string(),
        "-it".to_string(),
        "--context".to_string(),
        context.to_string(),
        "-n".to_string(),
        namespace.to_string(),
        pod_name.to_string(),
    ];
    if let Some(c) = container {
        args.push("-c".to_string());
        args.push(c.to_string());
    }
    // Freelens/Lens: sh -c "clear; (bash || ash || sh)"
    args.push("--".to_string());
    args.push("sh".to_string());
    args.push("-c".to_string());
    args.push(rl_core::ops::POD_SHELL_WRAPPER.to_string());

    let cmdline = format!("kubectl {}", args.join(" "));
    let _ = writeln!(io::stdout(), "\nrusticlens: {cmdline}\n");

    match Command::new("kubectl").args(&args).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => {
            let msg = format!(
                "{cmdline} exited with {status}. If the image has no shell (bash/ash/sh), exec cannot work; otherwise check RBAC / container selection."
            );
            let _ = writeln!(io::stderr(), "{msg}");
            Err(msg)
        }
        Err(err) => Err(format!("failed to run kubectl (is it on PATH?): {err}")),
    }
}

async fn handle_key(app: &mut TuiApp, key: KeyEvent) -> bool {
    if matches!(key.code, KeyCode::Esc) && app.screen_selection.is_some() {
        app.clear_screen_selection();
        return false;
    }

    // Shared manager: do not hard-lock input during background ops.
    // Navigation / quit / filter keep working; exclusive ops soft-refuse when busy.

    if app.log_view_open() {
        return handle_log_key(app, key);
    }

    if app.detail_search_active() {
        return handle_detail_search_key(app, key);
    }

    if app.search_mode {
        return handle_search_key(app, key);
    }

    if app.overlay_open() {
        return handle_overlay_key(app, key).await;
    }

    // Esc closes the detail pane when open.
    if matches!(key.code, KeyCode::Esc) && app.is_connected() && app.detail_panel_visible() {
        app.close_detail_panel();
        return false;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('d') if app.is_connected() => {
                app.prompt_delete();
                return false;
            }
            KeyCode::Char('t') if app.is_connected() => {
                app.add_cluster_tab();
                return false;
            }
            KeyCode::Char('w') if app.is_connected() => {
                app.close_cluster_tab().await;
                return false;
            }
            KeyCode::Char('f') if app.is_connected() => {
                app.enter_detail_search();
                return false;
            }
            KeyCode::Char('l') if app.is_connected() => {
                if app.active_kind == rl_core::ResourceKind::Service {
                    app.start_logs_for_service_selection().await;
                } else {
                    app.start_logs_for_selection().await;
                }
                return false;
            }
            _ => {}
        }
    }

    match key.code {
        KeyCode::Char('q') => return true,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,
        KeyCode::Char('?') => app.open_help(),
        KeyCode::Char(',') => app.open_settings(),
        KeyCode::Char('t') if app.is_connected() => app.toggle_theme(),
        KeyCode::Char('o') if app.is_connected() => app.toggle_overview(),
        KeyCode::Char('z') if app.is_connected() => {
            let effective = app.zoomed.unwrap_or(app.last_width < 110);
            app.zoomed = Some(!effective);
        }
        KeyCode::Char('[') if app.is_connected() => app.cycle_cluster_tab(-1).await,
        KeyCode::Char(']') if app.is_connected() => app.cycle_cluster_tab(1).await,
        KeyCode::Char('m') if app.is_connected() => app.open_action_menu(),
        KeyCode::Char('s') if app.is_connected() => app.prompt_scale(),
        KeyCode::Char('R') if app.is_connected() => app.restart_selection().await,
        KeyCode::Char('a') if app.is_connected() => app.request_apply_yaml(),
        KeyCode::Char('E') if app.is_connected() => app.request_edit_yaml(),
        KeyCode::Char('p') if app.is_connected() => app.prompt_port_forward(),
        KeyCode::Char('P') if app.is_connected() => app.open_port_forward_list(),
        KeyCode::Char('e') if app.is_connected() => app.request_exec_shell().await,
        KeyCode::Char('f') if app.is_connected() => app.toggle_favorite_selection(),
        KeyCode::Char('F') if app.is_connected() => app.open_favorites_picker(),
        KeyCode::Char('r') if app.is_connected() => {
            if app.view_mode == ViewMode::Overview {
                app.refresh_dashboard();
            } else {
                app.refresh().await;
            }
        }
        KeyCode::Char('r') if app.needs_connect() => app.retry_connect().await,
        KeyCode::Char('d') if app.is_connected() => app.load_detail().await,
        KeyCode::Char('1') if app.is_connected() && app.detail_panel_visible() => {
            app.set_detail_tab(DetailTab::Describe);
            app.load_detail().await;
        }
        KeyCode::Char('2') if app.is_connected() && app.detail_panel_visible() => {
            app.set_detail_tab(DetailTab::Events);
            app.load_detail().await;
        }
        KeyCode::Char('3') if app.is_connected() && app.detail_panel_visible() => {
            app.set_detail_tab(DetailTab::Metrics);
            app.load_detail().await;
        }
        KeyCode::Up => app.move_selection(-1),
        KeyCode::Down => app.move_selection(1),
        KeyCode::Char('k') => app.move_selection(-1),
        KeyCode::Char('j') => app.move_selection(1),
        KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('H')
            if app.is_connected() && app.detail_panel_visible() =>
        {
            app.detail_pan_or_focus_left();
        }
        KeyCode::Right | KeyCode::Char('l') if app.is_connected() && app.detail_panel_visible() => {
            app.detail_pan_right();
        }
        // Unambiguous pan keys (useful over SSH when arrows are remapped).
        // Note: `,` opens settings — do not reuse it here.
        KeyCode::Char('<') if app.is_connected() && app.detail_panel_visible() => {
            app.detail_pan_or_focus_left();
        }
        KeyCode::Char('>') | KeyCode::Char('.')
            if app.is_connected() && app.detail_panel_visible() =>
        {
            app.detail_pan_right();
        }
        KeyCode::Left | KeyCode::Char('h') => app.focus_left(),
        KeyCode::Right | KeyCode::Char('l') => app.focus_right(),
        KeyCode::Tab => {
            if app.is_connected() {
                app.next_kind().await;
            }
        }
        KeyCode::BackTab => {
            if app.is_connected() {
                app.prev_kind().await;
            }
        }
        KeyCode::Enter if app.is_connected() => {
            if app.focus == app::FocusPane::Sidebar {
                app.activate_sidebar_selection().await;
            } else {
                app.load_detail().await;
            }
        }
        KeyCode::Char('c') if app.is_connected() => app.open_context_picker().await,
        KeyCode::Char('n')
            if app.is_connected()
                && app.focus == app::FocusPane::Detail
                && !app.detail_search_query.is_empty() =>
        {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                app.detail_prev_match();
            } else {
                app.detail_next_match();
            }
        }
        KeyCode::Char('N')
            if app.is_connected()
                && app.focus == app::FocusPane::Detail
                && !app.detail_search_query.is_empty() =>
        {
            app.detail_prev_match();
        }
        KeyCode::Char('n') if app.is_connected() => app.open_namespace_picker().await,
        KeyCode::Char('L') if app.is_connected() => {
            if app.active_kind == rl_core::ResourceKind::Service {
                app.start_logs_for_service_selection().await;
            } else {
                app.start_logs_for_selection().await;
            }
        }
        KeyCode::Char('/') if app.is_connected() && app.focus == app::FocusPane::Detail => {
            app.enter_detail_search();
        }
        KeyCode::Char('/') if app.is_connected() => {
            app.enter_search_mode();
        }
        KeyCode::Char('y')
            if app.is_connected() && app.active_kind == rl_core::ResourceKind::Crd =>
        {
            app.next_crd_target().await;
        }
        KeyCode::Char('y') if app.is_connected() && !app.log_view_open() => {
            app.yank_selected_resource_name();
        }
        _ => {}
    }
    false
}

fn handle_log_key(app: &mut TuiApp, key: KeyEvent) -> bool {
    if app.log_search_active() {
        return handle_log_search_key(app, key);
    }

    // Ctrl+C copies the focused log line (does not quit while logs are open).
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        app.yank_focused_log_line();
        return false;
    }

    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => app.close_log_view(),
        KeyCode::Char('/') => app.enter_log_search(),
        KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::SHIFT) => app.log_prev_match(),
        KeyCode::Char('n') => app.log_next_match(),
        KeyCode::Up | KeyCode::Char('k') => app.log_scroll(-1),
        KeyCode::Down | KeyCode::Char('j') => app.log_scroll(1),
        KeyCode::PageUp => app.log_scroll(-10),
        KeyCode::PageDown => app.log_scroll(10),
        KeyCode::Char('f') => app.log_toggle_follow(),
        KeyCode::Char('t') => app.log_toggle_timestamps(),
        KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::SHIFT) => {
            app.log_follow_bottom()
        }
        KeyCode::Char('G') => app.log_follow_bottom(),
        KeyCode::Char('g') => app.log_scroll_top(),
        KeyCode::End => app.log_follow_bottom(),
        KeyCode::Home => app.log_scroll_top(),
        KeyCode::Char('y') | KeyCode::Char('Y') => app.yank_focused_log_line(),
        _ => {}
    }
    false
}

/// Global mouse handling: drag-select any on-screen text, plus wheel / click shortcuts.
fn handle_mouse(app: &mut TuiApp, mouse: MouseEvent, last_click: &mut Option<(u16, u16, Instant)>) {
    let screen_dragging = app.screen_selection.is_some_and(|s| s.dragging);

    // Wheel scrolls stay region-aware (and skip while drag-selecting).
    if !screen_dragging
        && matches!(
            mouse.kind,
            MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
                | MouseEventKind::ScrollLeft
                | MouseEventKind::ScrollRight
        )
    {
        if app.log_view_open() && !app.log_search_active() {
            match mouse.kind {
                MouseEventKind::ScrollUp => app.log_scroll(-3),
                MouseEventKind::ScrollDown => app.log_scroll(3),
                _ => {}
            }
            return;
        }
        if app.is_connected() && !app.log_view_open() && !app.overlay_open() {
            if app.detail_contains_pos(mouse.row, mouse.column) {
                app.focus = app::FocusPane::Detail;
                let mods = mouse.modifiers;
                // Most mice only emit vertical wheel. Horizontal pan via:
                // - ScrollLeft/ScrollRight (trackpad / tilt-wheel)
                // - Shift/Alt/Ctrl + vertical wheel
                // - vertical wheel while cursor is on the bottom ←→ scrollbar
                let want_hpan = matches!(
                    mouse.kind,
                    MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight
                ) || mods
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL)
                    || app.detail_hscroll_contains_pos(mouse.row, mouse.column);
                match mouse.kind {
                    MouseEventKind::ScrollLeft => app.scroll_detail_x_by(-1),
                    MouseEventKind::ScrollRight => app.scroll_detail_x_by(1),
                    MouseEventKind::ScrollUp if want_hpan => app.scroll_detail_x_by(-1),
                    MouseEventKind::ScrollDown if want_hpan => app.scroll_detail_x_by(1),
                    MouseEventKind::ScrollUp => app.scroll_detail_by(-3),
                    MouseEventKind::ScrollDown => app.scroll_detail_by(3),
                    _ => {}
                }
                return;
            }
            if app.table_contains_pos(mouse.row, mouse.column)
                && matches!(
                    mouse.kind,
                    MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                )
            {
                let visible = app
                    .table_layout
                    .map(|l| l.area.height.max(1) as usize)
                    .unwrap_or(10);
                match mouse.kind {
                    MouseEventKind::ScrollUp => app.scroll_table_by(-5, visible),
                    MouseEventKind::ScrollDown => app.scroll_table_by(5, visible),
                    _ => {}
                }
            }
        }
        return;
    }

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Right) => {
            if app.log_view_open() {
                if let Some(wrapped_row) = app.wrapped_row_at_terminal_pos(mouse.row, mouse.column)
                {
                    app.yank_log_line_at_wrapped_row(wrapped_row);
                }
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            let now = Instant::now();
            let is_double = last_click.is_some_and(|(col, row, t)| {
                col == mouse.column
                    && row == mouse.row
                    && now.duration_since(t) < Duration::from_millis(400)
            });
            *last_click = Some((mouse.column, mouse.row, now));

            if is_double {
                if app.log_view_open() {
                    if let Some(wrapped_row) =
                        app.wrapped_row_at_terminal_pos(mouse.row, mouse.column)
                    {
                        app.yank_log_line_at_wrapped_row(wrapped_row);
                        app.clear_screen_selection();
                        return;
                    }
                }
                if app.table_body_contains_pos(mouse.row, mouse.column) {
                    if let Some((line, _)) = app.table_pos_at_terminal(mouse.row, mouse.column) {
                        if line < app.table_lines.len() {
                            app.selected = line;
                        }
                        app.yank_selected_resource_name();
                        app.clear_screen_selection();
                        return;
                    }
                }
            }

            app.begin_screen_selection(mouse.row, mouse.column);
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            app.update_screen_selection(mouse.row, mouse.column);
        }
        MouseEventKind::Up(MouseButton::Left) => {
            let copied = app.finish_screen_selection();
            if copied {
                return;
            }
            // Click without drag: focus / select under the cursor.
            if app.log_view_open() && !app.log_search_active() {
                if let Some(wrapped_row) = app.wrapped_row_at_terminal_pos(mouse.row, mouse.column)
                {
                    app.set_log_focus_wrapped_row(wrapped_row);
                }
            } else if app.table_body_contains_pos(mouse.row, mouse.column) {
                if let Some((line, _)) = app.table_pos_at_terminal(mouse.row, mouse.column) {
                    if line < app.table_lines.len() {
                        app.selected = line;
                        app.focus = app::FocusPane::Table;
                    }
                }
            } else if app.detail_contains_pos(mouse.row, mouse.column) {
                app.focus = app::FocusPane::Detail;
            }
        }
        _ => {}
    }
}

fn handle_log_search_key(app: &mut TuiApp, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => {
            if app
                .log_view
                .as_ref()
                .is_some_and(|l| l.search_query.is_empty())
            {
                app.exit_log_search();
            } else {
                app.clear_log_search();
            }
        }
        KeyCode::Enter => app.exit_log_search(),
        KeyCode::Backspace => app.log_search_backspace(),
        KeyCode::Char('/') => app.exit_log_search(),
        KeyCode::Char(ch) if !ch.is_control() => app.log_search_push_char(ch),
        _ => {}
    }
    false
}

fn handle_search_key(app: &mut TuiApp, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => {
            if app.table_filter.is_empty() {
                app.exit_search_mode();
            } else {
                app.clear_search();
            }
        }
        KeyCode::Enter => app.exit_search_mode(),
        KeyCode::Backspace => app.search_backspace(),
        KeyCode::Char('/') => app.exit_search_mode(),
        KeyCode::Char(ch) if !ch.is_control() => app.search_push_char(ch),
        _ => {}
    }
    false
}

fn handle_detail_search_key(app: &mut TuiApp, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => {
            if app.detail_search_query.is_empty() {
                app.exit_detail_search();
            } else {
                app.clear_detail_search();
            }
        }
        KeyCode::Enter => app.exit_detail_search(),
        KeyCode::Backspace => app.detail_search_backspace(),
        KeyCode::Char('/') => app.exit_detail_search(),
        KeyCode::Char(ch) if !ch.is_control() => app.detail_search_push_char(ch),
        _ => {}
    }
    false
}

async fn handle_overlay_key(app: &mut TuiApp, key: KeyEvent) -> bool {
    if matches!(
        app.overlay,
        Some(Overlay::Settings {
            cursor: SettingsCursor::ExtraKubeconfigList,
            ..
        })
    ) && matches!(key.code, KeyCode::Char('d') | KeyCode::Delete)
    {
        if let Some(Overlay::Settings { path_selected, .. }) = app.overlay.clone() {
            if path_selected < app.extra_kubeconfig_paths.len() {
                let removed = app.extra_kubeconfig_paths.remove(path_selected);
                app.persist_ui_settings();
                app.status_message = format!("Removed kubeconfig: {removed}");
            }
        }
        return false;
    }

    // Overlays with a filter/value field own all typed letters (including j/k);
    // vim-style j/k navigation only applies to list-only overlays — arrows
    // move the selection everywhere.
    let text_overlay = app.overlay_accepts_text();
    match key.code {
        KeyCode::Esc => app.close_overlay(),
        KeyCode::Enter => app.picker_confirm().await,
        KeyCode::Up => app.picker_move(-1),
        KeyCode::Down => app.picker_move(1),
        KeyCode::Char('k') if !text_overlay => app.picker_move(-1),
        KeyCode::Char('j') if !text_overlay => app.picker_move(1),
        KeyCode::Backspace => app.picker_backspace(),
        KeyCode::Delete => app.input_delete_at_cursor(),
        KeyCode::Left => app.input_cursor_left(),
        KeyCode::Right => app.input_cursor_right(),
        KeyCode::Home => app.input_cursor_home(),
        KeyCode::End => app.input_cursor_end(),
        KeyCode::Char(ch) if !ch.is_control() => app.picker_push_char(ch),
        _ => {}
    }
    false
}

#[cfg(test)]
mod overlay_key_tests {
    use super::*;
    use app::{ListPickerState, PortForwardEntry};

    fn app_with(overlay: Overlay) -> TuiApp {
        let mut app = TuiApp::new();
        app.overlay = Some(overlay);
        app
    }

    fn picker_state() -> ListPickerState {
        ListPickerState {
            search: String::new(),
            selected: 0,
        }
    }

    fn char_key(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
    }

    #[tokio::test]
    async fn picker_filter_receives_j_and_k() {
        let mut app = app_with(Overlay::Namespace(picker_state()));
        handle_overlay_key(&mut app, char_key('k')).await;
        handle_overlay_key(&mut app, char_key('j')).await;
        handle_overlay_key(&mut app, char_key('s')).await;
        match &app.overlay {
            Some(Overlay::Namespace(state)) => assert_eq!(state.search, "kjs"),
            other => panic!("expected namespace picker, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn action_menu_filter_receives_j_and_k() {
        let mut app = app_with(Overlay::ActionMenu {
            items: Vec::new(),
            selected: 0,
            filter: String::new(),
        });
        handle_overlay_key(&mut app, char_key('k')).await;
        handle_overlay_key(&mut app, char_key('j')).await;
        match &app.overlay {
            Some(Overlay::ActionMenu { filter, .. }) => assert_eq!(filter, "kj"),
            other => panic!("expected action menu, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn input_prompt_receives_j_and_k() {
        let mut app = app_with(Overlay::input(
            "Path".into(),
            String::new(),
            app::InputPurpose::AddKubeconfigPath,
            None,
        ));
        handle_overlay_key(&mut app, char_key('k')).await;
        handle_overlay_key(&mut app, char_key('j')).await;
        match &app.overlay {
            Some(Overlay::Input { value, .. }) => assert_eq!(value, "kj"),
            other => panic!("expected input overlay, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn list_only_overlays_keep_vim_navigation() {
        let mut app = app_with(Overlay::PortForwardList { selected: 0 });
        app.port_forward_entries = vec![
            PortForwardEntry {
                id: 1,
                label: "a".into(),
                local_port: 8080,
                remote_port: 80,
            },
            PortForwardEntry {
                id: 2,
                label: "b".into(),
                local_port: 8081,
                remote_port: 81,
            },
        ];
        handle_overlay_key(&mut app, char_key('j')).await;
        assert!(matches!(
            app.overlay,
            Some(Overlay::PortForwardList { selected: 1 })
        ));
        handle_overlay_key(&mut app, char_key('k')).await;
        assert!(matches!(
            app.overlay,
            Some(Overlay::PortForwardList { selected: 0 })
        ));
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[tokio::test]
    async fn input_cursor_moves_and_edits_mid_text() {
        let mut app = app_with(Overlay::input(
            "Name".into(),
            "ac".into(),
            app::InputPurpose::TriggerCronJob,
            None,
        ));
        // Cursor starts at the end; move left and insert mid-text.
        handle_overlay_key(&mut app, key(KeyCode::Left)).await;
        handle_overlay_key(&mut app, char_key('b')).await;
        match &app.overlay {
            Some(Overlay::Input { value, cursor, .. }) => {
                assert_eq!(value, "abc");
                assert_eq!(*cursor, 2);
            }
            other => panic!("expected input overlay, got {other:?}"),
        }
        // Backspace deletes before the cursor, Delete removes the char under it.
        handle_overlay_key(&mut app, key(KeyCode::Backspace)).await;
        handle_overlay_key(&mut app, key(KeyCode::Delete)).await;
        match &app.overlay {
            Some(Overlay::Input { value, cursor, .. }) => {
                assert_eq!(value, "a");
                assert_eq!(*cursor, 1);
            }
            other => panic!("expected input overlay, got {other:?}"),
        }
        handle_overlay_key(&mut app, key(KeyCode::Home)).await;
        handle_overlay_key(&mut app, char_key('z')).await;
        handle_overlay_key(&mut app, key(KeyCode::End)).await;
        handle_overlay_key(&mut app, char_key('!')).await;
        match &app.overlay {
            Some(Overlay::Input { value, cursor, .. }) => {
                assert_eq!(value, "za!");
                assert_eq!(*cursor, 3);
            }
            other => panic!("expected input overlay, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod interactive_exec_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn interactive_hook_suspends_until_guard_dropped() {
        let (hook, rx) = make_interactive_exec_hook(std::thread::current().id());

        // Calls on the UI thread must not block waiting for the UI loop.
        drop(hook());
        assert!(rx.try_recv().is_err());

        let (got_guard_tx, got_guard_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_hook = hook.clone();
        let worker = std::thread::spawn(move || {
            let guard = worker_hook();
            got_guard_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            drop(guard);
        });

        let req = rx.recv_timeout(Duration::from_secs(2)).expect("request");
        req.started.send(()).unwrap();
        got_guard_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("guard acquired");
        assert!(
            req.finished
                .recv_timeout(Duration::from_millis(50))
                .is_err(),
            "terminal must stay suspended until guard is dropped"
        );
        release_tx.send(()).unwrap();
        req.finished
            .recv_timeout(Duration::from_secs(2))
            .expect("guard released");
        worker.join().unwrap();
    }
}
