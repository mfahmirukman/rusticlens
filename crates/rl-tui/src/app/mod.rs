mod detail;
mod features;
mod log;
mod navigation;
mod polling;
mod prelude;
mod selection;
mod state;

use prelude::*;

pub type SharedManager = Arc<RwLock<ClusterManager>>;

/// Ask the allocator to return freed heap pages to the OS. On glibc, clearing a
/// large `Vec<ResourceRow>` does not shrink RSS until arenas are trimmed.
pub(crate) fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

/// One candidate editor offered in the first-run picker.
#[derive(Debug, Clone)]
pub struct EditorCandidate {
    pub label: &'static str,
    /// Binary name looked up on `PATH`.
    pub binary: &'static str,
    /// Value persisted to `settings.json` (includes `--wait` for GUI editors).
    pub command: &'static str,
}

/// Editors offered when `settings.editor` is unset. GUI editors get `--wait` so the
/// TUI reads back the file only after the editor closes.
pub fn editor_candidates() -> &'static [EditorCandidate] {
    static CANDIDATES: &[EditorCandidate] = &[
        EditorCandidate {
            label: "Zed",
            binary: "zed",
            command: "zed --wait",
        },
        EditorCandidate {
            label: "VS Code",
            binary: "code",
            command: "code --wait",
        },
        EditorCandidate {
            label: "Neovim",
            binary: "nvim",
            command: "nvim",
        },
        EditorCandidate {
            label: "Vim",
            binary: "vim",
            command: "vim",
        },
        EditorCandidate {
            label: "Helix",
            binary: "hx",
            command: "hx",
        },
        EditorCandidate {
            label: "micro",
            binary: "micro",
            command: "micro",
        },
        EditorCandidate {
            label: "Emacs",
            binary: "emacs",
            command: "emacs",
        },
        EditorCandidate {
            label: "nano",
            binary: "nano",
            command: "nano",
        },
        EditorCandidate {
            label: "Sublime Text",
            binary: "subl",
            command: "subl --wait",
        },
    ];
    CANDIDATES
}

/// True if `binary` exists on `PATH`. No process spawn — scans `PATH` dirs.
pub fn editor_installed(binary: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| {
        let candidate = dir.join(binary);
        candidate.is_file()
    })
}

use crate::theme::ThemeMode;

pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    Describe,
    Events,
    Metrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Sidebar,
    Table,
    Detail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Browser,
    Overview,
}

#[derive(Debug, Clone)]
pub struct ListPickerState {
    pub search: String,
    pub selected: usize,
}

#[derive(Debug, Clone)]
pub enum PendingAction {
    Delete,
    Scale,
    Restart,
    TriggerCronJob,
    SuspendCronJob,
    ResumeCronJob,
    StartPortForward,
    ToggleFavorite,
    OpenLogs,
    OpenServiceLogs,
    ExecShell,
    ApplyYaml,
    EditYaml,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputPurpose {
    ScaleReplicas,
    PortForwardLocal,
    PortForwardRemote,
    AddKubeconfigPath,
    SetEditor,
    TriggerCronJob,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCursor {
    NativePortForward,
    ExternalLogs,
    Theme,
    AddKubeconfigPath,
    ExtraKubeconfigList,
    Editor,
}

/// A kubectl port-forward child plus the spec needed to restart it after a pod
/// restart or transient disconnect.
pub struct KubectlForward {
    pub child: Child,
    pub namespace: String,
    pub kind: ResourceKind,
    pub name: String,
    pub local_port: u16,
    pub remote_port: u16,
    pub restarts: u8,
}

pub enum PortForwardSession {
    Native(PortForwardHandle),
    Kubectl(KubectlForward),
}

impl PortForwardSession {
    pub fn stop(self) {
        match self {
            PortForwardSession::Native(handle) => handle.stop(),
            PortForwardSession::Kubectl(mut forward) => {
                let _ = forward.child.kill();
                let _ = forward.child.wait();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerPickerPurpose {
    Logs,
    ExternalLogs,
    Exec,
}

#[derive(Debug, Clone)]
pub struct PortForwardEntry {
    pub id: u64,
    pub label: String,
    pub local_port: u16,
    pub remote_port: u16,
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Overlay {
    Context(ListPickerState),
    Namespace(ListPickerState),
    Container {
        pod_name: String,
        containers: Vec<String>,
        state: ListPickerState,
        purpose: ContainerPickerPurpose,
    },
    Confirm {
        title: String,
        detail: String,
        action: PendingAction,
    },
    Input {
        prompt: String,
        value: String,
        purpose: InputPurpose,
        /// Secondary value (remote port for two-step PF, cronjob name for trigger).
        extra: Option<String>,
        /// Edit cursor as a char index into `value` (0..=char count).
        cursor: usize,
    },
    ActionMenu {
        items: Vec<crate::actions::ActionItem>,
        selected: usize,
        filter: String,
    },
    Favorites(ListPickerState),
    PortForwardList {
        selected: usize,
    },
    /// First-run editor picker shown when `settings.editor` is unset.
    EditorPicker(ListPickerState),
    Settings {
        cursor: SettingsCursor,
        path_selected: usize,
    },
    Help,
}

impl Overlay {
    /// Input overlay with the edit cursor placed at the end of the initial value.
    pub fn input(
        prompt: String,
        value: String,
        purpose: InputPurpose,
        extra: Option<String>,
    ) -> Self {
        let cursor = value.chars().count();
        Overlay::Input {
            prompt,
            value,
            purpose,
            extra,
            cursor,
        }
    }
}

pub struct LogView {
    pub pod_name: String,
    pub container: Option<String>,
    pub lines: Vec<String>,
    /// Cached soft-wrapped display rows (invalidated when width/lines change).
    wrapped_cache: Vec<String>,
    /// Source line index for each entry in `wrapped_cache`.
    wrapped_sources: Vec<usize>,
    wrap_cache_width: usize,
    pub scroll: usize,
    pub follow: bool,
    pub visible_lines: usize,
    pub wrap_width: usize,
    pub search_mode: bool,
    pub search_query: String,
    pub match_rows: Vec<usize>,
    pub match_cursor: usize,
    /// Whether to render the API timestamp prefix (toggle with `t`).
    pub show_timestamps: bool,
    matches_dirty: bool,
    pub error: Option<String>,
    /// Source line index to highlight after yank (all wrapped segments).
    pub highlight_source: Option<usize>,
    /// Last clicked / focused wrapped row (for `y` / Ctrl+C).
    pub focus_wrapped_row: Option<usize>,
    line_rx: mpsc::Receiver<String>,
    err_rx: mpsc::Receiver<String>,
    stream_task: JoinHandle<()>,
}

/// Screen region of the log body — used to map mouse clicks to wrapped rows.
#[derive(Debug, Clone, Copy)]
pub struct LogViewLayout {
    pub area: Rect,
    pub scroll: usize,
}

/// Screen region of the detail body — mouse scroll hit-testing.
#[derive(Debug, Clone, Copy)]
pub struct DetailLayout {
    /// Full detail column (tabs + body) for coarse mouse hit-testing.
    pub panel: Rect,
    /// Text viewport only.
    pub area: Rect,
    /// Bottom horizontal scrollbar track, if shown.
    pub hscroll_area: Option<Rect>,
    /// Visible text columns (excludes vertical scrollbar gutter).
    pub text_width: usize,
    #[allow(dead_code)]
    pub scroll: usize,
    #[allow(dead_code)]
    pub scroll_x: usize,
}

/// Screen region of the resource table.
#[derive(Debug, Clone, Copy)]
pub struct TableLayout {
    /// Full table panel (border + header + body) — used for mouse-wheel hit testing.
    pub panel: Rect,
    /// Data body only — used for drag-select hit testing.
    pub area: Rect,
    pub scroll: usize,
}

/// Text selection inside the detail or table pane (absolute content line/col).
#[derive(Debug, Clone, Copy)]
pub struct TextSelection {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub dragging: bool,
}

impl TextSelection {
    pub fn normalized(&self) -> ((usize, usize), (usize, usize)) {
        let a = (self.start_line, self.start_col);
        let b = (self.end_line, self.end_col);
        if a <= b {
            (a, b)
        } else {
            (b, a)
        }
    }
}

/// Backward-compatible alias used by detail code.
pub type DetailSelection = TextSelection;

pub struct TuiApp {
    pub connection: ConnectionState,
    pub manager: Option<SharedManager>,
    /// Mirrored for sync UI draws (updated on connect / context / namespace switch).
    pub active_context: String,
    pub active_namespace: String,
    pub active_kind: ResourceKind,
    pub sidebar_index: usize,
    pub focus: FocusPane,
    pub view_mode: ViewMode,
    /// `None` = auto (zoom focused pane on narrow terminals), `Some` = explicit.
    pub zoomed: Option<bool>,
    /// Last terminal width, used to resolve the zoom default from key handlers.
    pub last_width: u16,
    pub rows: Vec<ResourceRow>,
    /// (kind, store revision) last rendered from watches. Skips cloning unchanged
    /// rows and forces a full replace when any column changes.
    last_snapshot: Option<(ResourceKind, u64)>,
    pub selected: usize,
    pub contexts: Vec<String>,
    pub context_index: usize,
    /// Namespaces for the active context (picker + status bar).
    pub namespaces: Vec<String>,
    pub namespace_index: usize,
    pub namespaces_by_context: HashMap<String, Vec<String>>,
    pub detail_tab: DetailTab,
    pub detail_yaml: String,
    pub detail_events: String,
    pub detail_metrics: String,
    pub detail_scroll: u16,
    pub detail_scroll_x: usize,
    pub detail_layout: Option<DetailLayout>,
    pub detail_selection: Option<DetailSelection>,
    /// Find-in-detail (`/` when detail focused, or Ctrl+F).
    pub detail_search_mode: bool,
    pub detail_search_query: String,
    pub detail_match_rows: Vec<usize>,
    pub detail_match_cursor: usize,
    pub table_layout: Option<TableLayout>,
    pub table_selection: Option<TextSelection>,
    /// Display lines for the filtered resource table (for mouse selection / copy).
    pub table_lines: Vec<String>,
    pub table_scroll: usize,
    /// Full-frame cell grid captured after draw — enables selecting any on-screen text.
    pub screen_cells: Vec<Vec<String>>,
    /// Drag selection in terminal coordinates (`line` = row, `col` = column).
    pub screen_selection: Option<TextSelection>,
    pub status_message: String,
    /// Recent background events (watch restarts, port-forward death) surfaced
    /// in the footer/status line. Capped at 100.
    pub notifications: VecDeque<String>,
    pub error_message: Option<String>,
    pub crd_targets: Vec<CrdTarget>,
    pub selected_crd_index: usize,
    pub overlay: Option<Overlay>,
    pub log_view: Option<LogView>,
    pub log_layout: Option<LogViewLayout>,
    pub table_filter: String,
    pub search_mode: bool,
    pub theme_mode: ThemeMode,
    pub cluster_tabs: Vec<String>,
    pub favorites: Vec<FavoriteResource>,
    pub use_native_port_forward: bool,
    pub external_logs: bool,
    pub extra_kubeconfig_paths: Vec<String>,
    pub editor: Option<String>,
    /// Detected editors for the first-run picker. Order matches `editor_candidates()`.
    pub editor_candidates: Vec<EditorCandidate>,
    /// In-memory cache of non-watch kind rows (Helm, CRD instances) so switching
    /// back to a previously loaded kind renders instantly while a refresh runs.
    /// Key: (kind, namespace, selected CRD display name).
    pub kind_row_cache: HashMap<(ResourceKind, String, Option<String>), Vec<ResourceRow>>,
    /// Background kind-row load in flight (Helm/CRD). Polled each frame.
    pub kind_load: Option<KindLoad>,
    pub port_forwards: HashMap<u64, PortForwardSession>,
    pub port_forward_entries: Vec<PortForwardEntry>,
    pub next_port_forward_id: u64,
    pub dashboard: Option<ClusterDashboard>,
    /// Set by action handlers so main loop can suspend TUI for editor/exec.
    pub pending_external: Option<ExternalRequest>,
    connect_attempted: bool,
    /// Non-blocking connect so crossterm keeps draining mouse/key input.
    connect_task: Option<tokio::task::JoinHandle<Result<ClusterManager, rl_core::Error>>>,
    /// Non-blocking slow ops (context switch, namespace switch, describe) so the
    /// input loop stays responsive. Tasks clone `SharedManager` and lock briefly.
    pending_op: Option<PendingOp>,
    /// Pending log-open request set by a finished FetchContainers/FetchServicePods
    /// op — main loop opens the view next tick (needs async + &manager).
    pending_open_log: Option<PendingLogOpen>,
}

#[derive(Clone)]
pub enum PendingLogOpen {
    Pod {
        pod_name: String,
        container: Option<String>,
    },
    MultiPod {
        title: String,
        pod_names: Vec<String>,
    },
}

/// In-flight background op spawned off the crossterm input loop.
pub enum PendingOp {
    SwitchContext {
        context: String,
        handle: tokio::task::JoinHandle<SwitchContextOutcome>,
    },
    SwitchNamespace {
        namespace: String,
        handle: tokio::task::JoinHandle<SwitchNamespaceOutcome>,
    },
    LoadDetail {
        handle: tokio::task::JoinHandle<LoadDetailOutcome>,
    },
    FetchContainers {
        pod_name: String,
        external: bool,
        handle: tokio::task::JoinHandle<FetchContainersOutcome>,
    },
    FetchServicePods {
        service_name: String,
        external: bool,
        handle: tokio::task::JoinHandle<FetchServicePodsOutcome>,
    },
    Refresh {
        handle: tokio::task::JoinHandle<RefreshOutcome>,
    },
    RefreshDashboard {
        handle: tokio::task::JoinHandle<Result<ClusterDashboard, rl_core::Error>>,
    },
}

/// Background load of non-watch kind rows (Helm releases, CRD instances).
/// Separate from `PendingOp` so multiple kind switches don't clobber exclusive ops
/// and so cached rows render instantly while the refresh runs.
pub struct KindLoad {
    pub kind: ResourceKind,
    /// Cache key suffix: selected CRD target's display name for CRD, else None.
    pub crd_name: Option<String>,
    pub handle: tokio::task::JoinHandle<Result<Vec<ResourceRow>, rl_core::Error>>,
}

pub type SwitchContextOutcome = Result<SwitchContextResult, rl_core::Error>;

#[derive(Clone)]
pub struct SwitchContextResult {
    pub namespaces: Vec<String>,
    pub namespace_index: usize,
    pub crd_targets: Vec<CrdTarget>,
}

pub type SwitchNamespaceOutcome = Result<SwitchNamespaceResult, rl_core::Error>;

#[derive(Clone, Default)]
pub struct SwitchNamespaceResult {
    pub rows: Vec<ResourceRow>,
}

pub type LoadDetailOutcome = Result<LoadDetailResult, rl_core::Error>;

#[derive(Clone)]
pub enum LoadDetailResult {
    Describe(String),
    Events(String),
    Metrics(String),
}

pub type FetchContainersOutcome = Result<Vec<ContainerInfo>, rl_core::Error>;

pub type RefreshOutcome = Result<RefreshResult, rl_core::Error>;

#[derive(Clone)]
pub struct RefreshResult {
    pub contexts: Vec<String>,
    pub namespaces: Vec<String>,
    pub namespace_index: usize,
    pub rows: Vec<ResourceRow>,
}

pub type FetchServicePodsOutcome = Result<rl_core::ServicePods, rl_core::Error>;

#[derive(Debug, Clone)]
pub enum ExternalRequest {
    ApplyYaml,
    EditYaml {
        name: String,
    },
    ExecShell {
        name: String,
        container: Option<String>,
    },
}

fn find_detail_match_rows(content: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let q = query.to_lowercase();
    content
        .lines()
        .enumerate()
        .filter(|(_, line)| line.to_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

fn find_log_match_rows(wrapped: &[String], query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let q = query.to_lowercase();
    wrapped
        .iter()
        .enumerate()
        .filter(|(_, line)| line.to_lowercase().contains(&q))
        .map(|(idx, _)| idx)
        .collect()
}

fn filter_indices(items: &[String], search: &str) -> Vec<usize> {
    let query = search.to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, name)| query.is_empty() || name.to_lowercase().contains(&query))
        .map(|(idx, _)| idx)
        .collect()
}

/// Network work for a context switch, run off the input loop.
async fn switch_context_work(
    manager: SharedManager,
    context: &str,
    kind: ResourceKind,
    cached_namespaces: Option<Vec<String>>,
) -> SwitchContextOutcome {
    let mut guard = manager.write().await;
    guard.switch_context(context, kind).await?;
    let namespaces = if let Some(cached) = cached_namespaces.filter(|n| !n.is_empty()) {
        cached
    } else {
        guard.list_namespaces().await.unwrap_or_default()
    };
    let namespace_index = namespaces
        .iter()
        .position(|n| n == guard.namespace())
        .unwrap_or(0);
    let crd_targets = guard.crd_targets().to_vec();
    Ok(SwitchContextResult {
        namespaces,
        namespace_index,
        crd_targets,
    })
}

async fn load_detail_work(
    manager: SharedManager,
    kind: ResourceKind,
    name: &str,
    tab: DetailTab,
) -> LoadDetailOutcome {
    let guard = manager.read().await;
    match tab {
        DetailTab::Describe => Ok(LoadDetailResult::Describe(
            guard.resource_yaml_masked(kind, name).await?,
        )),
        DetailTab::Events => {
            let events = guard.resource_events(kind, name).await?;
            Ok(LoadDetailResult::Events(format_events_text(&events)))
        }
        DetailTab::Metrics => {
            if kind != ResourceKind::Pod {
                return Ok(LoadDetailResult::Metrics(
                    "Metrics are only available for pods (requires metrics-server).".into(),
                ));
            }
            let metrics = guard.pod_metrics().await?;
            let filtered: Vec<_> = metrics.into_iter().filter(|m| m.pod_name == name).collect();
            if filtered.is_empty() {
                Ok(LoadDetailResult::Metrics(
                    "No metrics for this pod (is metrics-server installed?)".into(),
                ))
            } else {
                Ok(LoadDetailResult::Metrics(format_metrics_text(&filtered)))
            }
        }
    }
}

async fn switch_namespace_work(
    manager: SharedManager,
    namespace: &str,
    kind: ResourceKind,
) -> SwitchNamespaceOutcome {
    let mut guard = manager.write().await;
    guard.set_namespace(namespace.to_string(), kind).await?;
    let rows = guard.list_rows(kind).await.unwrap_or_default();
    Ok(SwitchNamespaceResult { rows })
}

async fn refresh_work(
    manager: SharedManager,
    kind: ResourceKind,
    context: String,
) -> RefreshOutcome {
    let contexts = ClusterManager::list_contexts().await?;
    // Renew credentials and restart the watch under a brief write lock, then
    // snapshot the (fresh) client so the rest of the I/O runs unlocked.
    let (client, namespace, selected_crd) = {
        let mut guard = manager.write().await;
        guard.refresh_watch(kind).await?;
        guard.list_scope()
    };
    let namespaces = ClusterManager::list_namespaces_for(&client)
        .await
        .unwrap_or_default();
    let namespace_index = namespaces.iter().position(|n| n == &namespace).unwrap_or(0);
    let rows = if kind.uses_watch() {
        let guard = manager.read().await;
        guard.snapshot(kind).rows
    } else {
        ClusterManager::list_rows_in_scope(&client, &namespace, kind, selected_crd.as_ref())
            .await
            .unwrap_or_default()
    };
    let _ = context;
    Ok(RefreshResult {
        contexts,
        namespaces,
        namespace_index,
        rows,
    })
}

#[cfg(test)]
mod log_target_tests {
    use super::TuiApp;

    #[test]
    fn terminated_pods_skip_external_log_terminal() {
        let mut app = TuiApp::new();
        app.external_logs = true;
        assert!(!app.logs_external_for("Succeeded"));
        assert!(!app.logs_external_for("Failed"));
        assert!(app.logs_external_for("Running"));
        assert!(app.logs_external_for("Pending"));
        app.external_logs = false;
        assert!(!app.logs_external_for("Running"));
    }
}
