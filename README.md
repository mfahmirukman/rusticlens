# rusticlens

A native Rust Kubernetes IDE — a lightweight Freelens/Lens alternative without Electron.

Built with **egui** for the desktop UI, **ratatui** for the terminal UI, and **kube-rs** for cluster communication. One process, ~137 MB RSS idle, no Electron. [Measured comparison below](#comparison-with-freelens).

**Current version: 0.7.3**

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/mfahmirukman/rusticlens/develop/scripts/install.sh | bash
```

Installs `rusticlens` and `rusticlens-tui` from the latest GitHub Release into
`~/.local/bin` (override with `PREFIX=...`). On macOS or Linux with Homebrew:

```bash
brew install mfahmirukman/rusticlens/rusticlens
```

Tarballs and checksums are on the
[releases page](https://github.com/mfahmirukman/rusticlens/releases).

## Comparison with FreeLens

Measured Dec 2026 on the same host (X11/Xwayland, 1920x1080), both clients
pointed at the same kubeconfig and connected before sampling. RSS is the sum of
the whole process tree after the UI settled; FreeLens from Flatpak 2.1.0,
rusticlens 0.7.3 from the published release tarball.

| | rusticlens 0.7.3 | FreeLens 2.1.0 |
|---|---|---|
| Runtime | native Rust (egui) | Electron + TypeScript |
| Idle memory | **137 MB, 1 process** | 740-900 MB, 10-12 processes |
| Install size | **25 MB** GUI binary (+12 MB TUI; 15.4 MB tarball) | 587 MB Flatpak |
| Time to cluster connected | **~0.5 s** | 60-80 s to first window on this host |
| Terminal UI | yes (`rusticlens-tui`) | no |
| Extensions | TOML `on_connect` hooks | npm extension API |
| Packages | tarball/zip, AUR/Debian/Flatpak/Homebrew manifests | deb, rpm, AppImage, Flatpak, Snap, Homebrew, WinGet, Scoop, AUR |

Numbers move with cluster size, cache state and platform. Reproduce with:
launch the client, connect, wait for idle, then sum RSS over the process tree.

Feature-wise FreeLens remains ahead on extension ecosystem, Helm chart install,
Monaco YAML editing, Prometheus dashboards and node operations; see the
[roadmap](docs/ROADMAP.md).

## What's implemented

| Area | GUI (`rl-app`) | TUI (`rl-tui`) |
|------|----------------|----------------|
| Context / namespace switching | Yes | Yes |
| Multi-cluster tabs | Yes | Yes |
| Multi-kubeconfig merge | Yes | Yes (settings `,` + shared disk config) |
| Resource browsers (23 kinds + CRD + Helm) | Yes | Yes |
| Live watches + virtual scroll | Yes | Yes |
| Describe / Events / Metrics | Yes | Yes |
| Pod logs | Yes (polling) | Yes (polling; new-terminal pop-out) |
| Scale / restart workloads | Yes | Yes |
| Apply YAML | Yes | Yes (`--editor` / `$EDITOR`) |
| Favorites | Yes | Yes |
| Cluster overview dashboard | Yes | Yes |
| Port-forward | Yes (native + kubectl) | Yes (native + kubectl) |
| Embedded shell | Yes (optional feature) | — |
| External terminal (`kubectl exec`) | Yes | Yes (suspends TUI in current terminal) |
| Dark / light theme | Yes | Yes |
| TOML plugins (`on_connect`) | Yes | Yes |

See [Roadmap](docs/ROADMAP.md) for version history (v0.1–v0.7) and future work.

## Features (GUI)

### Cluster & navigation
- Load kubeconfig and switch contexts (including Teleport after `tsh login`)
- **Icon rail** for pinned contexts + **multi-cluster tabs** (open/switch/close contexts; tab list persisted)
- Freelens-inspired layout: collapsible sidebar, workload tabs, resource list + bottom logs panel
- Bottom log panel appears only once a pod log tab is open (hidden otherwise)
- **Detail panel** (Describe / Events / Metrics) opens on demand with **`D`** / palette Describe — not on row select alone; close with **✕** or **Esc** (selection stays)
- Namespace selector; UI state persisted in `~/.config/rusticlens/settings.json`
- **Cluster settings** — merge extra kubeconfig files and toggle native port-forward (Ctrl+K → Cluster settings)
- Shared cluster cache with TUI (`~/.cache/rusticlens/cluster-cache.json`); soft-refuse stacked context/namespace/refresh with `Busy — …`

### Resources (23 built-in kinds)
- **Workloads:** Pods, Deployments, StatefulSets, DaemonSets, ReplicaSets, Jobs, Cron Jobs, Horizontal Pod Autoscalers
- **Network:** Services, Ingresses, Network Policies
- **Storage:** PVCs, Storage Classes
- **Access:** Roles, Role Bindings, Cluster Roles, Cluster Role Bindings
- **Config:** ConfigMaps, Secrets
- **Cluster:** Namespaces, Nodes, Helm releases (from `owner=helm` secrets)
- **Custom:** CRD browser with per-type instance listing
- **Favorites:** pin from context menu; jump from sidebar
- **Overview:** namespace workload counts + cluster-wide pod stats + per-node CPU/memory (metrics-server)

### Operations
- Live watches with filterable, virtual-scrolled tables
- YAML describe with selectable text and in-panel search (**Ctrl+F**, Enter / Shift+Enter)
- Kubernetes events panel
- Pod logs via **time-based polling** (~10s) with container picker, follow-tail, load-older, search (`/`), copy/save
- Pod metrics panel (requires metrics-server)
- Delete with confirmation; CronJob trigger / suspend / resume
- Deployment & StatefulSet **scale** and **rollout restart** (context menu)
- **Apply YAML** (server-side apply) via command palette (**Ctrl+K**)
- **Dark / light theme** toggle (persisted)
- Copy `kubectl edit` / `kubectl exec`; open **external terminal** (`kubectl exec -it`), preferring the emulator hosting the session when detected
- **Embedded shell** — in-app Freelens-style `sh -c "clear; (bash || ash || sh)"` via kube API (see [known limitations](#known-limitations--bugs))
- **Port-forward** — native kube-rs for pods (default); kubectl fallback for services or when native fails
- **TOML plugins** — `~/.config/rusticlens/plugins/*.toml` with optional `on_connect` shell hook
- Command palette (**Ctrl+K**)

### Plugins

Drop a `.toml` file in `~/.config/rusticlens/plugins/` (an `example.toml` is created on first launch):

```toml
name = "my-hook"
description = "Runs when a cluster connection succeeds"
on_connect = "echo \"connected to $RUSTICLENS_CONTEXT\""
```

`on_connect` runs as `sh -c` in the background when you connect or switch context.

## Features (TUI)

Parity with the GUI for cluster ops, using overlays and `$EDITOR` / in-place `kubectl` where ratatui is a better fit than egui dialogs:

- Sidebar navigation across all resource kinds; resource table; detail pane opens on `d` (Describe / Events / Metrics) and closes with `Esc`
- Resource name filter (`/`) on every kind; detail find (`/` when detail focused, or `Ctrl+f`) with `n`/`N` matches
- Pod / service logs with search, follow (`f`), scroll; **line copy** via click focus + `y` / `Ctrl+C` / right-click / double-click
- **Logs in a new terminal** — `L` pops pod/service logs out to a new terminal window running `kubectl logs -f` via your `$SHELL`, in the same emulator rusticlens-tui runs in (e.g. Tilix; detected from the process tree, so shells/tmux are fine, with env fingerprints on macOS; override with `RUSTICLENS_TERMINAL=<binary>`). Falls back to common emulators, then to the built-in view. Toggle: settings `,` → `Logs in external terminal` (on by default)
- Context (`c`) / namespace (`n`) pickers; multi-cluster tabs (`[` / `]`, `Ctrl+t` add, `Ctrl+w` close)
- Overview dashboard (`o`); favorites (`f` / `F`); theme toggle (`t`); settings (`,`)
- Action menu (`m`): delete, scale, restart, CronJob trigger/suspend, port-forward, favorites
- Apply / edit YAML via `--editor`, `$VISUAL`/`$EDITOR`, or `vi` fallback (`a` / `E`); exec shell (`e`) suspends the TUI (Freelens-style `bash || ash || sh`)
- Port-forward start/list/stop (`p` / `P`); plugins run `on_connect` on connect / context switch
- Help overlay: `?`
- Shared cluster manager (`Arc<RwLock<ClusterManager>>`) — the UI keeps the connection while background tasks lock briefly; sidebar kind switches stay inline/snappy
- Context/namespace lists are cached in memory and on disk (`$XDG_CACHE_HOME/rusticlens/cluster-cache.json` or `~/.cache/rusticlens/cluster-cache.json`); namespace picker is instant; press `r` for a full reload (contexts + namespaces + rows + watch restart)
- While a heavy exclusive op runs (context switch, namespace switch, full refresh), navigation and quit stay live; starting another exclusive op soft-refuses with `Busy — …` (describe/logs/fetch run concurrently via read locks)
- **Non-blocking kind loads:** 18/20 resource kinds use live watches, so switching to them reads an in-memory snapshot instantly (no network). The two non-watch kinds — **Helm releases** and **CRD instances** — load in a background task instead of blocking the input loop: cached rows (if any) render immediately, then a fresh fetch fills them in. Switching away and back is instant on cache hit; `r` invalidates the cache and re-fetches. The input loop (keys, mouse, quit) never blocks on a kind switch.
- Mouse is optional: **on by default** (restored on quit/`kill`; watchdog covers hard kills). Disable with `rusticlens-tui --no-mouse` or `RUSTICLENS_NO_MOUSE=1`. While mouse mode is on, hold **Shift** to bypass it and use the terminal's native mouse — e.g. Tilix / GNOME Terminal right-click menu and select→copy (VTE terminals). Detail horizontal pan: Shift/Alt/Ctrl+wheel, wheel on the bottom ←→ bar, or trackpad side-swipe.
- **CLI flags:** `--version` / `-V`, `--no-mouse`, and `--editor CMD` to set the YAML editor (e.g. `rusticlens-tui --editor "zed --wait"`). Passing `--editor` persists the value to `settings.json`, so subsequent launches read it without the flag. Editor precedence: `--editor` flag → `editor` field in `settings.json` → `$VISUAL` → `$EDITOR` → `vi`. GUI editors like Zed / VS Code must pass `--wait` or the TUI reads back the file before you finish editing.
- **First-run editor picker:** when `editor` in `settings.json` is unset, the TUI opens a *Choose editor* overlay listing common editors (Zed, VS Code, Neovim, Vim, Helix, micro, Emacs, nano, Sublime Text) with live `installed` / `not installed` status (binary probed on `PATH`). Pick one and it writes the right value to `settings.json` (GUI editors automatically get `--wait`). Press `Esc` to skip and fall back to `$VISUAL`/`$EDITOR`/`vi` for that session. You can also change it later via the settings overlay (`,`) → *Editor* row.

| Key | Action |
|-----|--------|
| `m` | Action menu |
| `Ctrl+d` | Delete (confirm) |
| `s` / `R` | Scale / rollout restart |
| `a` / `E` | Apply / edit YAML in `--editor` / `$EDITOR` |
| `p` / `P` | Start / list port-forwards |
| `e` | Exec shell (current terminal; TUI suspends) |
| `L` | Pod/service logs — new terminal window when enabled, built-in view otherwise |
| `f` / `F` | Toggle favorite / jump |
| `o` | Overview dashboard |
| `t` | Theme toggle |
| `Ctrl+f` | Find in detail panel |
| `/` | Filter table names; find in detail or logs when that pane is focused |
| `[` / `]` | Prev/next cluster tab |
| `Ctrl+t` / `Ctrl+w` | Add / close cluster tab |
| `r` | Full refresh (contexts, namespaces, resource rows) |
| `,` / `?` | Settings / help |
| **Logs** | |
| click | Focus a log line |
| `y` / `Ctrl+C` | Copy focused log line |
| right-click / double-click | Copy line under cursor |
| `f` | Toggle follow |
| `n` / `N` | Next / prev search match |

### Clipboard (TUI yank / copy)

Copy uses real OS clipboard tools when available (`wl-copy`, `xclip`/`xsel`, `pbcopy` on macOS), then `arboard`, then OSC 52 as a last resort (SSH / locked-down terminals).

- **Wayland (recommended):** install `wl-clipboard` so yank/pastes into other apps work reliably.
  - Fedora/Nobara: `sudo dnf install wl-clipboard`
  - Debian/Ubuntu: `sudo apt install wl-clipboard`
  - Arch: `sudo pacman -S wl-clipboard`
- **X11:** `xclip` or `xsel`
- **macOS:** `pbcopy` is built-in
- OSC 52 alone is **not** enough on many Wayland terminals (they ignore it for security)

`wl-clipboard` is **optional** — rusticlens runs without it; only yank/copy into the system clipboard needs a working backend.

## Installation

### Quick install (Linux / macOS)

Downloads the latest GitHub Release for your platform, skips the download when already up to date, then replaces `rusticlens` and `rusticlens-tui` under `~/.local/bin` (override with `PREFIX`):

```bash
curl -fsSL https://raw.githubusercontent.com/mfahmirukman/rusticlens/develop/scripts/install.sh | bash
```

From a clone:

```bash
./scripts/install.sh
# PREFIX=/usr/local/bin ./scripts/install.sh
# FORCE=1 ./scripts/install.sh   # reinstall even if versions match
```

The script:

1. Resolves the latest `v*` release from GitHub
2. Compares against `~/.local/state/rusticlens/installed-version` (or `rusticlens* --version` if present)
3. Downloads the matching archive, verifies `SHA256SUMS` when possible
4. Atomically installs the new binaries and removes the previous ones
5. On macOS, clears quarantine (`xattr -cr`) so Gatekeeper is less likely to block first launch

Ensure `~/.local/bin` is on your `PATH`, then run `rusticlens` (GUI) or `rusticlens-tui` (TUI). To edit YAML in Zed: `rusticlens-tui --editor "zed --wait"`.

### Manual download

Pre-built archives: [GitHub Releases](https://github.com/mfahmirukman/rusticlens/releases) (`rusticlens` + `rusticlens-tui` for Linux x86_64, macOS universal, Windows x86_64).

**macOS:** unsigned builds may need a one-time unblock:

```bash
tar xzf rusticlens-*-macos-universal.tar.gz
xattr -cr rusticlens rusticlens-tui
./rusticlens          # GUI
./rusticlens-tui      # TUI
```

Or Finder: right-click → **Open** → **Open**.

## Known limitations & bugs

These are current behavioral limits worth knowing before daily use:

### Port-forward
- **Port picker** — “Start port-forward” prompts for local and remote ports (remote defaults to the service/pod port).
- **Pods only (native)** — kube-rs port-forward works for pods. **Services** always use a kubectl subprocess.
- **Auto-restart** — a kubectl forward that exits (pod restart/transient disconnect) is restarted up to 3 times and reported in the footer (`[!N]`); after that it is stopped and removed. Stop kills and waits for the child.
- **Local bind** — if the local port is already in use, forward setup fails with the bind error.

### Embedded shell
- **Not a full terminal** — line-based stdout/stderr in a text window; no PTY, no raw mode, no resize signal.
- **Shell only** — attaches with Freelens-style `sh -c "clear; (bash || ash || sh)"`; interactive TUIs (`vim`, `top`, `htop`) will not work well.
- **One session** — only one embedded exec at a time.

### Logs
- **Single-pod streams, multi-pod polls** — a single pod uses a live follow stream; service/multi-pod logs use `sinceTime` polling (default 10s, override with `RUSTICLENS_LOG_POLL_SECS`). The TUI pop-out runs real `kubectl logs -f` and needs `pods/log` RBAC.
- **Timestamp toggle** — press `t` in the log view to hide/show the API timestamp prefix.
- **Large logs** — each fetch is capped (lines/bytes) with a truncation marker; “load older” chunks are capped; very chatty pods may still feel sluggish.
- **Copy needs a clipboard backend** — see [Clipboard (TUI yank / copy)](#clipboard-tui-yank--copy); with `--mouse`, the terminal’s native select→copy is unavailable while the TUI is open. Workarounds: hold **Shift** while selecting/right-clicking to bypass mouse reporting (VTE terminals such as Tilix and GNOME Terminal), or run with `--no-mouse`.
- **Mouse leak / phantom typing** — tracking is **on by default**. Quit/`kill` (SIGTERM) restore mouse modes; a tiny watchdog also clears them after hard kills (`kill -9`). If you still see `65;37;36M`-style junk, run `printf '\e[?1000l\e[?1002l\e[?1003l\e[?1006l'` or `reset`, or start with `--no-mouse`.

### Multi-cluster
- **One active connection** — tabs switch contexts quickly and restore cached lists per context/namespace, but watches run for **one cluster at a time** (not parallel multi-cluster dashboards).

### Cluster & auth
- **Teleport / OIDC** — relies on kubeconfig `exec` plugins; run `tsh login` (or equivalent) before starting rusticlens.
- **Metrics & overview** — node CPU/memory on Overview needs **metrics-server**; without it, those fields stay empty.
- **Helm releases** — listed from Helm ownership secrets in the **current namespace** only (not cluster-wide release inventory).

### Plugins
- **Shell hooks only** — no WASM or native library plugins or UI extension points. `on_connect` and `on_disconnect` hooks are supported.
- **Background hooks** — hooks run via `sh -c`, are reaped (no zombies), capped at 60s, and their output is appended to `~/.cache/rusticlens/plugins/<name>.log`; exit status is logged.

### External terminal
- Requires a supported emulator on `PATH`. The emulator hosting the session is preferred when detected (Tilix, GNOME Terminal / KGX / Ptyxis, Konsole, kitty, Alacritty, WezTerm, Ghostty, foot, xfce4-terminal, Terminator, st, urxvt, LXTerminal, xterm); otherwise common emulators are tried. If none is found, use **Copy kubectl exec** or the embedded shell.
- **TUI log pop-out** (`L` with `Logs in external terminal` on) spawns in the emulator hosting the TUI when detected (`RUSTICLENS_TERMINAL=<binary>` overrides); over SSH or without a display it falls back to the built-in log view.

### Packaging
- Flatpak / Debian / Homebrew files under `packaging/` are **scaffolds** — not published to Flathub, apt repos, or Homebrew core yet.

### General
- **Early-stage** — error handling and edge cases (RBAC denied, very large clusters) are still being hardened. Watches now restart with capped backoff and failures are surfaced in the footer.
- **CI coverage** — unit tests plus a `kind` API smoke test (`crates/rl-core/tests/kind_smoke.rs`) run in GitHub Actions. There is no full GUI E2E; manual verification with kind/minikube is still recommended after UI changes.

Please [open an issue](https://github.com/mfahmirukman/rusticlens/issues) if you hit something not listed here.

## Environment variables

| Variable | Effect |
|---|---|
| `RUSTICLENS_LOG_POLL_SECS` | Multi-pod log poll interval (default `10`). |
| `RUSTICLENS_EXEC_INTERACTIVE=1` | Allow kube exec auth plugins to prompt (device-code/browser). Off by default so the TUI keeps stdin. |
| `RUSTICLENS_REVEAL_SECRETS=1` | Show Secret values in the describe view instead of `<redacted>`. |
| `RUSTICLENS_TERMINAL` | Terminal emulator binary for external pop-outs. |
| `RUSTICLENS_NO_MOUSE` / `RUSTICLENS_MOUSE` | Disable/enable mouse tracking (also `--no-mouse` / `--mouse`). |
| `RUST_LOG` | `tracing` filter for `~/.cache/rusticlens/tui.log`. |

Diagnostics: `rusticlens-tui --doctor` prints local environment/tool checks (no cluster connection);
`rusticlens-tui --check-update` compares the installed version with the latest GitHub release.

## Requirements

- Rust **1.100.0** (pinned via `rust-toolchain.toml`; only if building from source)
- A valid `~/.kube/config` (or `KUBECONFIG`)
- `kubectl` on PATH — optional for most GUI flows if native port-forward stays enabled; still needed for service port-forward, external terminal, and kubectl fallback
- Access to a Kubernetes cluster
- Optional clipboard tools for TUI copy (see above)
- Optional terminal emulator on `PATH` (Tilix, GNOME Terminal, Konsole, kitty, …) for TUI log pop-out and external-terminal actions; built-in views are used as fallback

### Teleport

```bash
tsh login --proxy=your-teleport.example.com
cargo run -p rl-app --release
```

## Build

```bash
cargo build --release
```

### Desktop GUI

```bash
cargo run -p rl-app --release
```

### Terminal UI

```bash
cargo run -p rl-tui --release
```

### Build options

```bash
# Without embedded shell (smaller feature set)
cargo run -p rl-app --no-default-features --features mimalloc

# Without mimalloc allocator
cargo build -p rl-app --release --no-default-features --features embedded-terminal
```

### Releases (maintainers)

Pushing an annotated semver tag publishes archives via GitHub Actions. Tag version must match `version` in the root `Cargo.toml`:

```bash
git tag -a v0.5.0 -m "rusticlens v0.5.0"
git push origin v0.5.0
```

See [Development — Releases](docs/DEVELOPMENT.md#releases-github-actions) for details.

### Packaging (scaffolds)

- Flatpak: `packaging/flatpak/com.rusticlens.Rusticlens.yml`
- Debian: `packaging/debian/`
- Homebrew: `packaging/homebrew/rusticlens.rb`

## Keyboard shortcuts (GUI)

| Key | Action |
|-----|--------|
| `Ctrl+K` | Command palette |
| `R` | Refresh watches |
| `D` | Open detail panel (Describe) for selected resource |
| `L` | Open logs for selected pod |
| `E` | Show events for selected resource |
| `Esc` | Close detail panel (keeps row selection) |
| `Ctrl+F` | Focus search in Describe / Events |
| `/` | Focus log search (when a log tab is open) |

## Testing with a local cluster

### kind

```bash
kind create cluster
cargo run -p rl-app --release
```

### minikube

```bash
minikube start
cargo run -p rl-app --release
```

```bash
kubectl create deployment nginx --image=nginx
kubectl get pods
```

## Project structure

```
crates/
  rl-core/   # Kubernetes engine (kube-rs, watchers, ops, CRD, metrics, helm)
  rl-app/    # egui desktop application
  rl-tui/    # ratatui terminal browser
packaging/   # Flatpak, Debian, Homebrew scaffolds
docs/
  ARCHITECTURE.md
  DEVELOPMENT.md
  ROADMAP.md
```

## Memory tuning

Release builds use thin LTO and `mimalloc` (enabled by default).

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [Development guide](docs/DEVELOPMENT.md)
- [Roadmap](docs/ROADMAP.md)

## License

MIT
