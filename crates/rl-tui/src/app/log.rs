use super::prelude::*;
use super::*;

impl TuiApp {
    pub async fn start_logs_for_selection(&mut self) {
        if self.active_kind != ResourceKind::Pod {
            self.error_message = Some("Logs are only available for pods.".into());
            return;
        }
        let Some(row_idx) = self.selected_row_index() else {
            self.error_message = Some("No pod selected.".into());
            return;
        };
        let Some(row) = self.rows.get(row_idx).cloned() else {
            self.error_message = Some("No pod selected.".into());
            return;
        };
        let Some(manager) = self.manager.clone() else {
            return;
        };

        let pod_name = row.name.clone();
        self.status_message = format!("Loading containers for {pod_name}…");
        self.error_message = None;
        let work_pod = pod_name.clone();
        let handle = tokio::spawn(async move {
            let guard = manager.read().await;
            guard.pod_containers(&work_pod).await
        });
        self.pending_op = Some(PendingOp::FetchContainers {
            pod_name,
            external: self.logs_external_for(&row.status),
            handle,
        });
    }

    pub(super) fn apply_fetch_containers(
        &mut self,
        pod_name: String,
        external: bool,
        outcome: FetchContainersOutcome,
    ) {
        self.status_message.clear();
        match outcome {
            Ok(containers) if containers.len() > 1 => {
                let purpose = if external {
                    ContainerPickerPurpose::ExternalLogs
                } else {
                    ContainerPickerPurpose::Logs
                };
                self.overlay = Some(Overlay::Container {
                    pod_name,
                    containers: containers.into_iter().map(|c| c.name).collect(),
                    state: ListPickerState {
                        search: String::new(),
                        selected: 0,
                    },
                    purpose,
                });
            }
            Ok(containers) if external => {
                let container = containers.first().map(|c| c.name.clone());
                self.spawn_external_pod_logs(&pod_name, container.as_deref());
            }
            Ok(containers) => {
                let container = containers.first().map(|c| c.name.clone());
                self.pending_open_log = Some(PendingLogOpen::Pod {
                    pod_name,
                    container,
                });
            }
            Err(err) => self.error_message = Some(err.user_message()),
        }
    }

    /// Spawn `kubectl logs -f` in a new terminal emulator; fall back to the
    /// built-in log view when no emulator can be launched (e.g. over SSH).
    pub(super) fn spawn_external_pod_logs(&mut self, pod_name: &str, container: Option<&str>) {
        match rl_core::spawn_kubectl_logs_terminal(
            &self.active_context,
            &self.active_namespace,
            pod_name,
            container,
        ) {
            Ok(_child) => {
                self.status_message = format!("Opened logs for {pod_name} in a new terminal");
            }
            Err(_) => {
                self.status_message = "No terminal emulator found — using built-in log view".into();
                self.pending_open_log = Some(PendingLogOpen::Pod {
                    pod_name: pod_name.to_string(),
                    container: container.map(str::to_string),
                });
            }
        }
    }

    pub async fn start_logs_for_service_selection(&mut self) {
        if self.active_kind != ResourceKind::Service {
            self.error_message = Some("Service logs are only available for Services.".into());
            return;
        }
        let Some(row_idx) = self.selected_row_index() else {
            self.error_message = Some("No service selected.".into());
            return;
        };
        let Some(row) = self.rows.get(row_idx).cloned() else {
            self.error_message = Some("No service selected.".into());
            return;
        };
        let Some(manager) = self.manager.clone() else {
            return;
        };

        let service_name = row.name.clone();
        self.status_message = format!("Finding pods for {service_name}…");
        self.error_message = None;
        let work_svc = service_name.clone();
        let handle = tokio::spawn(async move {
            let guard = manager.read().await;
            guard.pods_for_service(&work_svc).await
        });
        self.pending_op = Some(PendingOp::FetchServicePods {
            service_name,
            external: self.external_logs,
            handle,
        });
    }

    pub(super) fn apply_fetch_service_pods(
        &mut self,
        service_name: String,
        external: bool,
        outcome: FetchServicePodsOutcome,
    ) {
        self.status_message.clear();
        match outcome {
            Ok(info) if info.names.is_empty() => {
                self.error_message = Some(format!(
                    "No pods match service `{service_name}` (missing or empty selector?)."
                ));
            }
            Ok(info) => {
                let selector = info.selector;
                let mut pods = info.names;
                // `-l` matches every pod, so kubectl needs headroom for all of them.
                let total_pods = pods.len();
                const MAX_SERVICE_LOG_PODS: usize = 40;
                if pods.len() > MAX_SERVICE_LOG_PODS {
                    let dropped = pods.len() - MAX_SERVICE_LOG_PODS;
                    pods.truncate(MAX_SERVICE_LOG_PODS);
                    self.status_message = format!(
                        "Service has many pods; streaming first {MAX_SERVICE_LOG_PODS} (+{dropped} skipped)."
                    );
                }
                if external {
                    if let Some(selector) = selector.as_deref() {
                        match rl_core::spawn_kubectl_selector_logs_terminal(
                            &self.active_context,
                            &self.active_namespace,
                            selector,
                            total_pods,
                        ) {
                            Ok(_child) => {
                                self.status_message = format!(
                                    "Opened logs for svc/{service_name} ({total_pods} pods) in a new terminal"
                                );
                                return;
                            }
                            Err(_) => {
                                self.status_message =
                                    "No terminal emulator found — using built-in log view".into();
                            }
                        }
                    }
                }
                let title = format!("svc/{service_name} ({} pods)", pods.len());
                self.pending_open_log = Some(PendingLogOpen::MultiPod {
                    title,
                    pod_names: pods,
                });
            }
            Err(err) => self.error_message = Some(err.user_message()),
        }
    }

    pub(super) async fn open_log_view(&mut self, pod_name: String, container: Option<String>) {
        self.close_log_view();
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let guard = manager.read().await;
        let (line_tx, line_rx) = mpsc::channel(8_192);
        let (err_tx, err_rx) = mpsc::channel(8);
        let stream_task =
            guard.spawn_log_stream(pod_name.clone(), container.clone(), true, line_tx, err_tx);
        drop(guard);

        self.log_view = Some(LogView {
            pod_name,
            container,
            lines: Vec::new(),
            wrapped_cache: Vec::new(),
            wrapped_sources: Vec::new(),
            wrap_cache_width: 0,
            scroll: 0,
            follow: true,
            visible_lines: 1,
            wrap_width: 80,
            search_mode: false,
            search_query: String::new(),
            match_rows: Vec::new(),
            match_cursor: 0,
            show_timestamps: true,
            matches_dirty: false,
            error: None,
            highlight_source: None,
            focus_wrapped_row: None,
            line_rx,
            err_rx,
            stream_task,
        });
        self.error_message = None;
    }

    pub(super) async fn open_multi_pod_log_view(&mut self, title: String, pod_names: Vec<String>) {
        self.close_log_view();
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let guard = manager.read().await;
        let (line_tx, line_rx) = mpsc::channel(8_192);
        let (err_tx, err_rx) = mpsc::channel(8);
        let stream_task = guard.spawn_multi_pod_log_stream(pod_names, true, line_tx, err_tx);
        drop(guard);

        self.log_view = Some(LogView {
            pod_name: title,
            container: None,
            lines: Vec::new(),
            wrapped_cache: Vec::new(),
            wrapped_sources: Vec::new(),
            wrap_cache_width: 0,
            scroll: 0,
            follow: true,
            visible_lines: 1,
            wrap_width: 80,
            search_mode: false,
            search_query: String::new(),
            match_rows: Vec::new(),
            match_cursor: 0,
            show_timestamps: true,
            matches_dirty: false,
            error: None,
            highlight_source: None,
            focus_wrapped_row: None,
            line_rx,
            err_rx,
            stream_task,
        });
        self.error_message = None;
        self.status_message = "Polling service pod logs — Esc/q to close".into();
    }

    pub fn log_scroll(&mut self, delta: i32) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.follow = false;
        let max = log.max_scroll();
        let next = log.scroll as i32 + delta;
        log.scroll = next.clamp(0, max as i32) as usize;
    }

    pub fn log_follow_bottom(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.follow = true;
        log.scroll_to_bottom();
    }

    /// Toggle the API timestamp prefix in the log view (`t`).
    pub fn log_toggle_timestamps(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.show_timestamps = !log.show_timestamps;
        log.invalidate_wrap_cache();
    }

    pub fn log_toggle_follow(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.follow = !log.follow;
        if log.follow {
            log.scroll_to_bottom();
        }
    }

    pub fn log_scroll_top(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.follow = false;
        log.scroll = 0;
    }

    pub fn prepare_log_view(&mut self, visible_lines: usize, wrap_width: usize) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.visible_lines = visible_lines.max(1);
        let width = wrap_width.max(1);
        if log.wrap_width != width {
            log.wrap_width = width;
            log.invalidate_wrap_cache();
        }
        log.ensure_wrap_cache();
        if log.matches_dirty {
            log.recompute_matches();
        }
        if log.follow {
            log.scroll_to_bottom();
        } else {
            log.scroll = log.scroll.min(log.max_scroll());
        }
    }

    pub fn log_search_active(&self) -> bool {
        self.log_view.as_ref().is_some_and(|log| log.search_mode)
    }

    pub fn enter_log_search(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.search_mode = true;
        log.follow = false;
    }

    pub fn clear_log_search(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.search_query.clear();
        log.match_rows.clear();
        log.match_cursor = 0;
        log.search_mode = false;
        log.matches_dirty = false;
    }

    pub fn exit_log_search(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.search_mode = false;
        if log.matches_dirty {
            log.recompute_matches();
        }
        if !log.search_query.is_empty() {
            log.scroll_to_current_match();
        }
    }

    pub fn log_search_push_char(&mut self, ch: char) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.search_query.push(ch);
        log.matches_dirty = true;
        log.recompute_matches();
        log.scroll_to_current_match();
    }

    pub fn log_search_backspace(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        log.search_query.pop();
        log.matches_dirty = true;
        log.recompute_matches();
        log.scroll_to_current_match();
    }

    pub fn log_next_match(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        if log.match_rows.is_empty() {
            return;
        }
        log.match_cursor = (log.match_cursor + 1) % log.match_rows.len();
        log.scroll_to_current_match();
    }

    pub fn log_prev_match(&mut self) {
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        if log.match_rows.is_empty() {
            return;
        }
        log.match_cursor = if log.match_cursor == 0 {
            log.match_rows.len() - 1
        } else {
            log.match_cursor - 1
        };
        log.scroll_to_current_match();
    }

    pub fn yank_log_line_at_wrapped_row(&mut self, wrapped_row: usize) {
        if let Some(log) = self.log_view.as_mut() {
            log.focus_wrapped_row = Some(wrapped_row);
        }
        let Some(log) = self.log_view.as_mut() else {
            return;
        };
        let source = log.source_line_for_wrapped_row(wrapped_row);
        let Some(text) = log.lines.get(source).cloned() else {
            return;
        };
        match crate::clipboard::copy_text(&text) {
            Ok(()) => {
                log.highlight_source = Some(source);
                self.status_message = format!(
                    "Copied full log line to clipboard ({}/{})",
                    source + 1,
                    log.lines.len()
                );
                self.error_message = None;
            }
            Err(err) => {
                // Still mark the row so the user sees which line was targeted.
                log.highlight_source = Some(source);
                self.error_message = Some(format!("Clipboard unavailable: {err}"));
            }
        }
    }

    /// Copy the focused / highlighted log line (or the top visible row as fallback).
    pub fn yank_focused_log_line(&mut self) {
        let Some(log) = self.log_view.as_ref() else {
            return;
        };
        let wrapped = log
            .focus_wrapped_row
            .or_else(|| {
                log.highlight_source
                    .and_then(|src| log.wrapped_sources.iter().position(|&s| s == src))
            })
            .unwrap_or(log.scroll);
        self.yank_log_line_at_wrapped_row(wrapped);
    }

    pub fn set_log_focus_wrapped_row(&mut self, wrapped_row: usize) {
        if let Some(log) = self.log_view.as_mut() {
            log.focus_wrapped_row = Some(wrapped_row);
            log.highlight_source = Some(log.source_line_for_wrapped_row(wrapped_row));
            log.follow = false;
        }
    }

    pub fn wrapped_row_at_terminal_pos(&self, row: u16, column: u16) -> Option<usize> {
        let layout = self.log_layout?;
        let area = layout.area;
        if column < area.x
            || column >= area.x.saturating_add(area.width)
            || row < area.y
            || row >= area.y.saturating_add(area.height)
        {
            return None;
        }
        let local = (row - area.y) as usize;
        let wrapped_row = layout.scroll.saturating_add(local);
        let log = self.log_view.as_ref()?;
        if wrapped_row < log.wrapped_lines().len() {
            Some(wrapped_row)
        } else {
            None
        }
    }
}

impl LogView {
    pub fn wrapped_lines(&self) -> &[String] {
        &self.wrapped_cache
    }

    pub fn source_line_for_wrapped_row(&self, wrapped_row: usize) -> usize {
        self.wrapped_sources
            .get(wrapped_row)
            .copied()
            .unwrap_or_else(|| self.lines.len().saturating_sub(1))
    }

    pub(super) fn invalidate_wrap_cache(&mut self) {
        self.wrap_cache_width = 0;
        self.wrapped_cache.clear();
        self.wrapped_sources.clear();
        if !self.search_query.is_empty() {
            self.matches_dirty = true;
        }
    }

    pub(super) fn ensure_wrap_cache(&mut self) {
        let width = self.wrap_width.max(1);
        if self.wrap_cache_width == width
            && self.wrapped_sources.len() == self.wrapped_cache.len()
            && cache_covers_lines(&self.wrapped_sources, self.lines.len())
        {
            return;
        }
        self.rebuild_wrap_cache();
    }

    pub(super) fn rebuild_wrap_cache(&mut self) {
        let width = self.wrap_width.max(1);
        let display: Vec<String> = if self.show_timestamps {
            self.lines.clone()
        } else {
            self.lines
                .iter()
                .map(|line| rl_core::ops::strip_log_timestamp(line).to_string())
                .collect()
        };
        let (wrapped, sources) = wrap_log_lines_with_sources(&display, width);
        self.wrapped_cache = wrapped;
        self.wrapped_sources = sources;
        self.wrap_cache_width = width;
        if !self.search_query.is_empty() {
            self.matches_dirty = true;
        }
    }

    pub(super) fn max_scroll(&self) -> usize {
        self.wrapped_cache
            .len()
            .saturating_sub(self.visible_lines.max(1))
    }

    pub(super) fn scroll_to_bottom(&mut self) {
        self.ensure_wrap_cache();
        self.scroll = self.max_scroll();
    }

    pub(super) fn recompute_matches(&mut self) {
        self.ensure_wrap_cache();
        self.match_rows = find_log_match_rows(&self.wrapped_cache, &self.search_query);
        if self.match_cursor >= self.match_rows.len() {
            self.match_cursor = 0;
        }
        self.matches_dirty = false;
    }

    pub(super) fn scroll_to_current_match(&mut self) {
        let Some(&row) = self.match_rows.get(self.match_cursor) else {
            return;
        };
        self.follow = false;
        self.ensure_wrap_cache();
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll.saturating_add(self.visible_lines) {
            self.scroll = row.saturating_sub(self.visible_lines / 2);
        }
        self.scroll = self.scroll.min(self.max_scroll());
    }

    pub fn current_match_row(&self) -> Option<usize> {
        self.match_rows.get(self.match_cursor).copied()
    }

    /// Append one source line; wrap segments are added incrementally when cache is warm.
    pub(super) fn push_line(&mut self, line: String) {
        // Colored pod logs otherwise render raw `\x1b[32m…` escapes in the TUI.
        let line = if line.contains('\x1b') {
            rl_core::ops::strip_ansi_codes(&line)
        } else {
            line
        };
        let source_idx = self.lines.len();
        let width = self.wrap_width.max(1);
        if self.wrap_cache_width == width {
            let display = if self.show_timestamps {
                line.as_str()
            } else {
                rl_core::ops::strip_log_timestamp(&line)
            };
            append_wrapped_line(
                &mut self.wrapped_cache,
                &mut self.wrapped_sources,
                display,
                source_idx,
                width,
            );
        } else {
            self.invalidate_wrap_cache();
        }
        self.lines.push(line);
        if !self.search_query.is_empty() {
            self.matches_dirty = true;
        }
        // Cap in `after_batch_ingest` so a burst trims once, not once per line.
    }

    pub(super) fn after_batch_ingest(&mut self) {
        if self.lines.len() > LOG_BUFFER_MAX_LINES {
            let excess = self.lines.len() - LOG_BUFFER_MAX_LINES;
            self.lines.drain(0..excess);
            self.invalidate_wrap_cache();
            if let Some(src) = self.highlight_source.as_mut() {
                *src = src.saturating_sub(excess);
            }
        }
        self.ensure_wrap_cache();
        if self.matches_dirty {
            // Defer full rematch until paint if the query is active; cheap path when empty.
            if self.search_query.is_empty() {
                self.matches_dirty = false;
                self.match_rows.clear();
            }
        }
        if self.follow {
            self.scroll = self.max_scroll();
        } else {
            self.scroll = self.scroll.min(self.max_scroll());
        }
    }
}

fn cache_covers_lines(sources: &[usize], line_count: usize) -> bool {
    match sources.last() {
        None => line_count == 0,
        Some(&last) => last + 1 == line_count,
    }
}

fn append_wrapped_line(
    wrapped: &mut Vec<String>,
    sources: &mut Vec<usize>,
    line: &str,
    source_idx: usize,
    width: usize,
) {
    let width = width.max(1);
    if line.is_empty() {
        wrapped.push(String::new());
        sources.push(source_idx);
        return;
    }
    let chars: Vec<char> = line.chars().collect();
    let mut start = 0;
    while start < chars.len() {
        let end = (start + width).min(chars.len());
        wrapped.push(chars[start..end].iter().collect());
        sources.push(source_idx);
        start = end;
    }
}

fn wrap_log_lines_with_sources(lines: &[String], width: usize) -> (Vec<String>, Vec<usize>) {
    let width = width.max(1);
    let mut wrapped = Vec::new();
    let mut sources = Vec::new();
    for (source_idx, line) in lines.iter().enumerate() {
        append_wrapped_line(&mut wrapped, &mut sources, line, source_idx, width);
    }
    (wrapped, sources)
}
