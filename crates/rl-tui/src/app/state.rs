use super::prelude::*;
use super::*;

impl TuiApp {
    pub fn new() -> Self {
        let settings = load_settings();
        let disk_cache = load_cluster_cache();
        let theme_mode = ThemeMode::from_settings();
        let cluster_tabs = if settings.open_cluster_tabs.is_empty() {
            settings
                .last_context
                .clone()
                .into_iter()
                .collect::<Vec<_>>()
        } else {
            settings.open_cluster_tabs.clone()
        };
        Self {
            connection: ConnectionState::Disconnected,
            manager: None,
            active_context: String::new(),
            active_namespace: String::new(),
            active_kind: ResourceKind::Pod,
            sidebar_index: 0,
            focus: FocusPane::Table,
            view_mode: ViewMode::Browser,
            zoomed: None,
            last_width: 0,
            rows: Vec::new(),
            last_snapshot: None,
            selected: 0,
            contexts: disk_cache.contexts,
            context_index: 0,
            namespaces: Vec::new(),
            namespace_index: 0,
            namespaces_by_context: disk_cache.namespaces_by_context,
            detail_tab: DetailTab::Describe,
            detail_yaml: String::new(),
            detail_events: String::new(),
            detail_metrics: String::new(),
            detail_scroll: 0,
            detail_scroll_x: 0,
            detail_layout: None,
            detail_selection: None,
            detail_search_mode: false,
            detail_search_query: String::new(),
            detail_match_rows: Vec::new(),
            detail_match_cursor: 0,
            table_layout: None,
            table_selection: None,
            table_lines: Vec::new(),
            table_scroll: 0,
            screen_cells: Vec::new(),
            screen_selection: None,
            status_message: String::new(),
            notifications: VecDeque::new(),
            error_message: None,
            crd_targets: Vec::new(),
            selected_crd_index: 0,
            overlay: None,
            log_view: None,
            log_layout: None,
            table_filter: String::new(),
            search_mode: false,
            theme_mode,
            cluster_tabs,
            favorites: settings.favorites,
            use_native_port_forward: settings.use_native_port_forward,
            external_logs: settings.external_logs,
            extra_kubeconfig_paths: settings.extra_kubeconfig_paths.clone(),
            editor: settings.editor.clone(),
            editor_candidates: editor_candidates().to_vec(),
            kind_row_cache: HashMap::new(),
            kind_load: None,
            port_forwards: HashMap::new(),
            port_forward_entries: Vec::new(),
            next_port_forward_id: 1,
            dashboard: None,
            pending_external: None,
            connect_attempted: false,
            connect_task: None,
            pending_op: None,
            pending_open_log: None,
        }
    }

    pub(super) fn cluster_cache_snapshot(&self) -> ClusterCache {
        ClusterCache {
            contexts: self.contexts.clone(),
            namespaces_by_context: self.namespaces_by_context.clone(),
        }
    }

    pub(super) fn save_cluster_cache_async(&self) {
        let cache = self.cluster_cache_snapshot();
        tokio::task::spawn_blocking(move || {
            let _ = save_cluster_cache(&cache);
        });
    }

    pub(super) fn sync_namespaces_for_context(&mut self, context: &str) {
        if let Some(cached) = self.namespaces_by_context.get(context).cloned() {
            self.namespaces = cached;
            self.namespace_index = self
                .namespaces
                .iter()
                .position(|n| n == self.active_namespace.as_str())
                .unwrap_or(0);
        }
    }

    pub(super) fn update_namespace_cache(&mut self, context: &str, namespaces: Vec<String>) {
        self.namespaces_by_context
            .insert(context.to_string(), namespaces.clone());
        if context == self.active_context {
            self.namespaces = namespaces;
        }
        self.save_cluster_cache_async();
    }

    /// True while a heavy exclusive op is in flight (context / namespace / full refresh).
    pub fn exclusive_op_open(&self) -> bool {
        matches!(
            self.pending_op,
            Some(
                PendingOp::SwitchContext { .. }
                    | PendingOp::SwitchNamespace { .. }
                    | PendingOp::Refresh { .. }
                    | PendingOp::RefreshDashboard { .. }
            )
        )
    }

    pub(super) fn abort_lightweight_pending(&mut self) {
        let Some(op) = self.pending_op.take() else {
            return;
        };
        match op {
            PendingOp::LoadDetail { handle } => handle.abort(),
            PendingOp::FetchContainers { handle, .. } => handle.abort(),
            PendingOp::FetchServicePods { handle, .. } => handle.abort(),
            other => self.pending_op = Some(other),
        }
    }

    pub fn persist_ui_settings(&self) {
        let mut settings = load_settings();
        settings.theme = Some(self.theme_mode.as_str().to_string());
        settings.open_cluster_tabs = self.cluster_tabs.clone();
        settings.favorites = self.favorites.clone();
        settings.use_native_port_forward = self.use_native_port_forward;
        settings.external_logs = self.external_logs;
        settings.extra_kubeconfig_paths = self.extra_kubeconfig_paths.clone();
        settings.editor = self.editor.clone();
        let _ = save_settings(&settings);
    }

    pub fn fire_plugins(&self, context: &str) {
        rl_core::ensure_plugins_dir();
        let mut registry = rl_core::plugins::PluginRegistry::new();
        rl_core::plugin_loader::load_manifest_plugins(&mut registry);
        registry.notify_connected(context);
    }

    pub fn enter_search_mode(&mut self) {
        self.search_mode = true;
        self.focus = FocusPane::Table;
    }

    pub fn exit_search_mode(&mut self) {
        self.search_mode = false;
    }

    pub fn clear_search(&mut self) {
        self.table_filter.clear();
        self.clamp_table_selection();
    }

    pub fn search_push_char(&mut self, ch: char) {
        self.table_filter.push(ch);
        self.selected = 0;
        self.detail_scroll = 0;
        self.clear_detail();
    }

    pub fn search_backspace(&mut self) {
        self.table_filter.pop();
        self.clamp_table_selection();
    }

    pub fn filtered_row_indices(&self) -> Vec<usize> {
        if self.table_filter.is_empty() {
            return (0..self.rows.len()).collect();
        }
        let query = self.table_filter.to_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.name.to_lowercase().contains(&query))
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn selected_row_index(&self) -> Option<usize> {
        self.filtered_row_indices().get(self.selected).copied()
    }

    pub(super) fn clamp_table_selection(&mut self) {
        let count = self.filtered_row_indices().len();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    pub fn log_view_open(&self) -> bool {
        self.log_view.is_some()
    }

    pub fn close_log_view(&mut self) {
        if let Some(log) = self.log_view.take() {
            log.stream_task.abort();
        }
        self.log_layout = None;
        if self.status_message.contains("Polling service pod logs") {
            self.status_message.clear();
        }
        super::release_free_memory();
    }

    /// External `kubectl logs -f` exits immediately for terminated pods
    /// (e.g. finished CronJob runs), closing the terminal window before the
    /// logs can be read — those open in the built-in view instead.
    pub fn logs_external_for(&self, pod_status: &str) -> bool {
        // `spawn_kubectl_logs_terminal` refuses without a usable display (SSH,
        // headless) and the caller then falls back to the built-in log view.
        self.external_logs && !matches!(pod_status, "Succeeded" | "Failed")
    }

    pub fn poll_log_lines(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        // Cap intake per tick so a multi-pod flood cannot freeze the UI loop.
        // Wrap updates are incremental, so a larger batch is fine.
        const MAX_LINES_PER_TICK: usize = 1_024;
        let mut received = 0usize;
        while received < MAX_LINES_PER_TICK {
            match log.line_rx.try_recv() {
                Ok(line) => {
                    log.push_line(line);
                    received += 1;
                }
                Err(_) => break,
            }
        }
        while let Ok(err) = log.err_rx.try_recv() {
            log.error = Some(err);
        }
        if received > 0 {
            log.after_batch_ingest();
        }
    }

    pub fn overlay_open(&self) -> bool {
        self.overlay.is_some()
    }

    /// True when the open overlay takes typed input (picker filter / prompt value),
    /// so plain letters must reach the field instead of being used as shortcuts.
    pub fn overlay_accepts_text(&self) -> bool {
        matches!(
            self.overlay,
            Some(
                Overlay::Context(_)
                    | Overlay::Namespace(_)
                    | Overlay::Container { .. }
                    | Overlay::Favorites(_)
                    | Overlay::ActionMenu { .. }
                    | Overlay::Input { .. }
            )
        )
    }

    pub fn close_overlay(&mut self) {
        self.overlay = None;
    }

    pub fn needs_connect(&self) -> bool {
        matches!(
            self.connection,
            ConnectionState::Disconnected | ConnectionState::Failed(_)
        )
    }

    /// Start a background connect on first launch (does not block the event loop).
    pub fn kickoff_connect_if_needed(&mut self) {
        if self.connect_task.is_some()
            || matches!(
                self.connection,
                ConnectionState::Connecting | ConnectionState::Connected
            )
            || self.connect_attempted
        {
            return;
        }
        self.spawn_connect();
    }

    pub(super) fn spawn_connect(&mut self) {
        if self.connect_task.is_some() {
            return;
        }
        self.connection = ConnectionState::Connecting;
        self.connect_attempted = true;
        self.error_message = None;
        self.status_message = "Connecting...".into();
        let kind = self.active_kind;
        self.connect_task = Some(tokio::spawn(async move {
            ClusterManager::connect_default(kind).await
        }));
    }

    /// Abort an in-flight connect so quit/`q` is never stuck waiting on kube auth.
    pub fn cancel_connect(&mut self) {
        if let Some(handle) = self.connect_task.take() {
            handle.abort();
        }
        if matches!(self.connection, ConnectionState::Connecting) {
            self.connection = ConnectionState::Disconnected;
            self.status_message = "Connect cancelled.".into();
        }
    }

    /// Apply a finished background connect without stalling crossterm reads.
    pub async fn poll_connect(&mut self) {
        let Some(handle) = self.connect_task.as_ref() else {
            return;
        };
        if !handle.is_finished() {
            return;
        }
        let Some(handle) = self.connect_task.take() else {
            return;
        };
        match handle.await {
            Ok(Ok(manager)) => self.apply_connected_manager(manager).await,
            Ok(Err(err)) => {
                let msg = err.user_message();
                self.connection = ConnectionState::Failed(msg.clone());
                self.manager = None;
                self.status_message.clear();
                self.error_message = Some(msg);
            }
            Err(err) if err.is_cancelled() => {
                self.connection = ConnectionState::Disconnected;
                self.status_message = "Connect cancelled.".into();
            }
            Err(err) => {
                let msg = format!("Connect task failed: {err}");
                self.connection = ConnectionState::Failed(msg.clone());
                self.manager = None;
                self.status_message.clear();
                self.error_message = Some(msg);
            }
        }
    }

    pub(super) async fn apply_connected_manager(&mut self, mut manager: ClusterManager) {
        // Mark connected before slow follow-up so the UI/input loop stays responsive.
        self.connection = ConnectionState::Connected;
        self.status_message = "Connected".into();
        self.error_message = None;

        let ctx = manager.context().to_string();
        let active_ns = manager.namespace().to_string();
        self.active_context = ctx.clone();
        self.active_namespace = active_ns.clone();

        // Do the namespace call on the owned manager *before* sharing it: holding a
        // write lock across the network await froze the UI on slow links.
        let namespaces = if let Some(cached) = self.namespaces_by_context.get(&ctx) {
            cached.clone()
        } else {
            let listed = manager.list_namespaces().await.unwrap_or_default();
            self.update_namespace_cache(&ctx, listed.clone());
            listed
        };
        let namespace_index = namespaces
            .iter()
            .position(|n| n == active_ns.as_str())
            .unwrap_or(0);
        self.crd_targets = manager.crd_targets().to_vec();
        if self.active_kind == ResourceKind::Crd && !self.crd_targets.is_empty() {
            let target = self.crd_targets[self
                .selected_crd_index
                .min(self.crd_targets.len().saturating_sub(1))]
            .clone();
            manager.set_selected_crd(Some(target));
        }
        self.namespaces = namespaces;
        self.namespace_index = namespace_index;
        if !self.cluster_tabs.iter().any(|t| t == &ctx) {
            self.cluster_tabs.push(ctx.clone());
        }
        self.manager = Some(Arc::new(RwLock::new(manager)));
        self.last_snapshot = None;
        self.sync_context_list().await;
        self.fire_plugins(&ctx);
        self.persist_ui_settings();
        self.pull_rows_now().await;
        self.update_status_from_rows();
    }

    pub async fn retry_connect(&mut self) {
        if self.connect_task.is_some() {
            return;
        }
        self.connection = ConnectionState::Disconnected;
        self.connect_attempted = false;
        self.spawn_connect();
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.connection, ConnectionState::Connected)
    }

    /// Soft-refuse starting another exclusive op while one is in flight.
    pub(super) fn busy_soft_refuse(&mut self) -> bool {
        if self.exclusive_op_open() {
            if self.status_message.is_empty() || !self.status_message.starts_with("Busy") {
                self.status_message = "Busy — wait for current request (or press q to quit)".into();
            }
            true
        } else {
            false
        }
    }

    pub(super) fn update_status_from_rows(&mut self) {
        if self.active_context.is_empty() {
            return;
        }
        self.status_message = format!(
            "{} / {} — {} items",
            self.active_context,
            self.active_namespace,
            self.rows.len()
        );
    }

    /// Snapshot watched kinds without blocking on a write lock or restarting watches.
    pub async fn pull_rows_now(&mut self) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let kind = self.active_kind;
        if kind == ResourceKind::Crd {
            if self.crd_targets.is_empty() {
                self.rows.clear();
                self.status_message = "No CRDs in cluster".into();
                return;
            }
            let idx = self
                .selected_crd_index
                .min(self.crd_targets.len().saturating_sub(1));
            let target = self.crd_targets[idx].clone();
            let mut guard = manager.write().await;
            guard.set_selected_crd(Some(target));
            drop(guard);
        }
        if kind.uses_watch() {
            if let Ok(guard) = manager.try_read() {
                self.rows = guard.snapshot(kind).rows;
                self.last_snapshot = None;
            }
            if self.selected >= self.rows.len() {
                self.selected = self.rows.len().saturating_sub(1);
            }
            self.clamp_table_selection();
            self.update_status_from_rows();
        } else {
            // Non-watch kinds (Helm, CRD): don't block the input loop. Render cached
            // rows instantly if present, then refresh in the background.
            self.load_kind_rows_async().await;
        }
    }

    /// Cache key for non-watch kind rows: (kind, namespace, CRD display name?).
    pub(super) fn kind_cache_key(
        &self,
        kind: ResourceKind,
    ) -> (ResourceKind, String, Option<String>) {
        let crd_name = if kind == ResourceKind::Crd {
            self.crd_targets
                .get(
                    self.selected_crd_index
                        .min(self.crd_targets.len().saturating_sub(1)),
                )
                .map(|t| t.display_name.clone())
        } else {
            None
        };
        (kind, self.active_namespace.clone(), crd_name)
    }
}
