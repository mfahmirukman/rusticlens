use super::prelude::*;
use super::*;

impl TuiApp {
    pub(super) fn move_sidebar(&mut self, delta: i32) {
        let kinds: &[ResourceKind] = crate::ui::sidebar_kinds();
        let current = self.sidebar_index.min(kinds.len().saturating_sub(1));
        let next = (current as i32 + delta).clamp(0, kinds.len() as i32 - 1) as usize;
        self.sidebar_index = next;
    }

    pub(super) fn scroll_detail(&mut self, delta: i32) {
        let content = self.detail_content();
        let max_scroll = content.lines().count().saturating_sub(1) as i32;
        let next = self.detail_scroll as i32 + delta;
        self.detail_scroll = next.clamp(0, max_scroll) as u16;
    }

    pub fn scroll_detail_x_by(&mut self, delta: i32) {
        let width = self
            .detail_layout
            .map(|l| l.text_width.max(1))
            .unwrap_or(40);
        let max_x = self.detail_max_scroll_x(width);
        if max_x == 0 {
            self.status_message = "Detail fits width — nothing to pan".into();
            return;
        }
        // One “page” step; keep at least 8 columns so a single keypress is obvious.
        let step = (width / 3).max(8) as i32;
        let next = self.detail_scroll_x as i32 + delta.signum() * step;
        self.detail_scroll_x = next.clamp(0, max_x as i32) as usize;
        self.status_message = format!("Detail pan {}/{}", self.detail_scroll_x, max_x);
    }

    pub fn detail_max_scroll_x(&self, viewport_width: usize) -> usize {
        let max_len = self
            .detail_content()
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(0);
        max_len.saturating_sub(viewport_width.max(1))
    }

    /// Pan detail horizontally. Works whenever the detail pane is open (focus optional).
    pub fn detail_pan_or_focus_left(&mut self) {
        if !self.detail_panel_visible() {
            self.focus_left();
            return;
        }
        self.focus = FocusPane::Detail;
        if self.detail_scroll_x > 0 {
            self.scroll_detail_x_by(-1);
        } else {
            self.focus_left();
        }
    }

    pub fn detail_pan_right(&mut self) {
        if !self.detail_panel_visible() {
            self.focus_right();
            return;
        }
        self.focus = FocusPane::Detail;
        self.scroll_detail_x_by(1);
    }

    pub fn focus_left(&mut self) {
        self.focus = match self.focus {
            FocusPane::Detail => FocusPane::Table,
            FocusPane::Table => FocusPane::Sidebar,
            FocusPane::Sidebar => FocusPane::Sidebar,
        };
    }

    pub fn focus_right(&mut self) {
        self.focus = match self.focus {
            FocusPane::Sidebar => FocusPane::Table,
            FocusPane::Table if self.detail_panel_visible() => FocusPane::Detail,
            FocusPane::Table => FocusPane::Table,
            FocusPane::Detail => FocusPane::Detail,
        };
    }

    pub async fn activate_sidebar_selection(&mut self) {
        let kinds: &[ResourceKind] = crate::ui::sidebar_kinds();
        if let Some(kind) = kinds.get(self.sidebar_index) {
            self.set_kind(*kind).await;
            // Move on to the resource list; in zoom mode the sidebar is the only
            // visible pane, so staying here would hide the kind just chosen.
            self.focus = FocusPane::Table;
        }
    }

    pub async fn next_kind(&mut self) {
        let kinds: &[ResourceKind] = crate::ui::sidebar_kinds();
        let idx = kinds
            .iter()
            .position(|k| *k == self.active_kind)
            .unwrap_or(0);
        let next = (idx + 1) % kinds.len();
        self.set_kind(kinds[next]).await;
    }

    pub async fn prev_kind(&mut self) {
        let kinds: &[ResourceKind] = crate::ui::sidebar_kinds();
        let idx = kinds
            .iter()
            .position(|k| *k == self.active_kind)
            .unwrap_or(0);
        let prev = if idx == 0 { kinds.len() - 1 } else { idx - 1 };
        self.set_kind(kinds[prev]).await;
    }

    pub(super) async fn set_kind(&mut self, kind: ResourceKind) {
        if self.exclusive_op_open() {
            self.busy_soft_refuse();
            return;
        }
        self.abort_lightweight_pending();
        self.active_kind = kind;
        self.last_snapshot = None;
        self.sidebar_index = crate::ui::kind_sidebar_index(kind);
        self.selected = 0;
        self.detail_scroll = 0;
        self.detail_scroll_x = 0;
        self.table_filter.clear();
        self.search_mode = false;
        self.table_scroll = 0;
        self.table_selection = None;
        self.clear_detail();

        if let Some(manager) = self.manager.clone() {
            let mut guard = manager.write().await;
            if let Err(err) = guard.set_active_kind(kind).await {
                self.error_message = Some(err.user_message());
            }
        }
        self.pull_rows_now().await;
        super::release_free_memory();
    }

    pub(super) async fn sync_context_list(&mut self) {
        if let Ok(contexts) = ClusterManager::list_contexts().await {
            self.contexts = contexts;
            self.context_index = self
                .contexts
                .iter()
                .position(|c| c == self.active_context.as_str())
                .unwrap_or(0);
            self.save_cluster_cache_async();
        }
    }

    pub async fn open_context_picker(&mut self) {
        self.sync_context_list().await;
        let selected = self
            .filtered_context_indices("")
            .iter()
            .position(|idx| *idx == self.context_index)
            .unwrap_or(0);
        self.overlay = Some(Overlay::Context(ListPickerState {
            search: String::new(),
            selected,
        }));
    }

    pub async fn open_namespace_picker(&mut self) {
        if self.namespaces.is_empty() {
            let ctx = self.active_context.clone();
            self.sync_namespaces_for_context(&ctx);
        }
        let selected = self
            .filtered_namespace_indices("")
            .iter()
            .position(|idx| *idx == self.namespace_index)
            .unwrap_or(0);
        self.overlay = Some(Overlay::Namespace(ListPickerState {
            search: String::new(),
            selected,
        }));
    }

    pub fn picker_indices(&self) -> Vec<usize> {
        match &self.overlay {
            Some(Overlay::Context(state)) => self.filtered_context_indices(&state.search),
            Some(Overlay::Namespace(state)) => self.filtered_namespace_indices(&state.search),
            Some(Overlay::Container {
                state, containers, ..
            }) => filter_indices(containers, &state.search),
            Some(Overlay::Favorites(state)) => self.filtered_favorite_indices(&state.search),
            Some(Overlay::EditorPicker(state)) => self.filtered_editor_indices(&state.search),
            _ => Vec::new(),
        }
    }

    pub fn filtered_favorite_indices(&self, search: &str) -> Vec<usize> {
        let query = search.to_lowercase();
        self.favorites
            .iter()
            .enumerate()
            .filter(|(_, fav)| {
                if query.is_empty() {
                    return true;
                }
                format!("{}/{}/{}", fav.kind, fav.namespace, fav.name)
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn filtered_editor_indices(&self, search: &str) -> Vec<usize> {
        let query = search.to_lowercase();
        self.editor_candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                query.is_empty()
                    || c.label.to_lowercase().contains(&query)
                    || c.binary.to_lowercase().contains(&query)
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Open the first-run editor picker. Caller decides whether to show it.
    pub fn show_editor_picker(&mut self) {
        self.overlay = Some(Overlay::EditorPicker(ListPickerState {
            search: String::new(),
            selected: 0,
        }));
    }

    pub(super) fn filtered_context_indices(&self, search: &str) -> Vec<usize> {
        filter_indices(&self.contexts, search)
    }

    pub(super) fn filtered_namespace_indices(&self, search: &str) -> Vec<usize> {
        filter_indices(&self.namespaces, search)
    }

    pub(super) fn picker_filtered_indices(&self, search: &str) -> Vec<usize> {
        match &self.overlay {
            Some(Overlay::Context(_)) => self.filtered_context_indices(search),
            Some(Overlay::Namespace(_)) => self.filtered_namespace_indices(search),
            Some(Overlay::Container { containers, .. }) => filter_indices(containers, search),
            Some(Overlay::Favorites(_)) => self.filtered_favorite_indices(search),
            Some(Overlay::EditorPicker(_)) => self.filtered_editor_indices(search),
            _ => Vec::new(),
        }
    }

    pub(super) fn overlay_list_state_mut(&mut self) -> Option<&mut ListPickerState> {
        match &mut self.overlay {
            Some(
                Overlay::Context(state)
                | Overlay::Namespace(state)
                | Overlay::Favorites(state)
                | Overlay::EditorPicker(state),
            ) => Some(state),
            Some(Overlay::Container { state, .. }) => Some(state),
            _ => None,
        }
    }

    pub(super) fn overlay_search(&self) -> Option<String> {
        match &self.overlay {
            Some(
                Overlay::Context(state)
                | Overlay::Namespace(state)
                | Overlay::Favorites(state)
                | Overlay::EditorPicker(state),
            ) => Some(state.search.clone()),
            Some(Overlay::Container { state, .. }) => Some(state.search.clone()),
            Some(Overlay::ActionMenu { filter, .. }) => Some(filter.clone()),
            _ => None,
        }
    }

    pub fn picker_move(&mut self, delta: i32) {
        if let Some(Overlay::ActionMenu {
            items,
            selected,
            filter,
        }) = &mut self.overlay
        {
            let filtered: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    filter.is_empty() || item.label.to_lowercase().contains(&filter.to_lowercase())
                })
                .map(|(i, _)| i)
                .collect();
            if filtered.is_empty() {
                *selected = 0;
                return;
            }
            let cur = filtered.iter().position(|i| i == selected).unwrap_or(0) as i32;
            let next = (cur + delta).clamp(0, filtered.len() as i32 - 1) as usize;
            *selected = filtered[next];
            return;
        }
        if let Some(Overlay::PortForwardList { selected }) = &mut self.overlay {
            let len = self.port_forward_entries.len();
            if len == 0 {
                *selected = 0;
                return;
            }
            let next = *selected as i32 + delta;
            *selected = next.clamp(0, len as i32 - 1) as usize;
            return;
        }
        if let Some(Overlay::Settings {
            cursor,
            path_selected,
        }) = &mut self.overlay
        {
            let max = 5i32;
            let cur = match cursor {
                SettingsCursor::NativePortForward => 0,
                SettingsCursor::ExternalLogs => 1,
                SettingsCursor::Theme => 2,
                SettingsCursor::AddKubeconfigPath => 3,
                SettingsCursor::ExtraKubeconfigList => 4,
                SettingsCursor::Editor => 5,
            };
            let next = (cur + delta).clamp(0, max);
            *cursor = match next {
                0 => SettingsCursor::NativePortForward,
                1 => SettingsCursor::ExternalLogs,
                2 => SettingsCursor::Theme,
                3 => SettingsCursor::AddKubeconfigPath,
                4 => SettingsCursor::ExtraKubeconfigList,
                _ => SettingsCursor::Editor,
            };
            if *cursor == SettingsCursor::ExtraKubeconfigList
                && !self.extra_kubeconfig_paths.is_empty()
            {
                let plen = self.extra_kubeconfig_paths.len();
                let pnext = *path_selected as i32 + delta;
                *path_selected = pnext.clamp(0, plen as i32 - 1) as usize;
            }
            return;
        }
        if matches!(self.overlay, Some(Overlay::Help | Overlay::Confirm { .. })) {
            return;
        }
        if let Some(Overlay::Input { .. }) = &self.overlay {
            return;
        }
        let search = match self.overlay_search() {
            Some(search) => search,
            None => return,
        };
        let indices = self.picker_filtered_indices(&search);
        let Some(state) = self.overlay_list_state_mut() else {
            return;
        };
        if indices.is_empty() {
            state.selected = 0;
            return;
        }
        let next = state.selected as i32 + delta;
        state.selected = next.clamp(0, indices.len() as i32 - 1) as usize;
    }

    pub fn picker_push_char(&mut self, ch: char) {
        if let Some(Overlay::ActionMenu {
            filter,
            selected,
            items,
        }) = &mut self.overlay
        {
            filter.push(ch);
            let filtered: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.label.to_lowercase().contains(&filter.to_lowercase()))
                .map(|(i, _)| i)
                .collect();
            *selected = filtered.first().copied().unwrap_or(0);
            return;
        }
        if let Some(Overlay::Input { value, cursor, .. }) = &mut self.overlay {
            if !ch.is_control() {
                let idx = value
                    .char_indices()
                    .nth(*cursor)
                    .map(|(i, _)| i)
                    .unwrap_or(value.len());
                value.insert(idx, ch);
                *cursor += 1;
            }
            return;
        }
        let search = {
            let Some(state) = self.overlay_list_state_mut() else {
                return;
            };
            state.search.push(ch);
            state.search.clone()
        };
        self.clamp_picker_selection(&search);
    }

    pub fn picker_backspace(&mut self) {
        if let Some(Overlay::ActionMenu {
            filter,
            selected,
            items,
        }) = &mut self.overlay
        {
            filter.pop();
            let filtered: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    filter.is_empty() || item.label.to_lowercase().contains(&filter.to_lowercase())
                })
                .map(|(i, _)| i)
                .collect();
            *selected = filtered.first().copied().unwrap_or(0);
            return;
        }
        if let Some(Overlay::Input { value, cursor, .. }) = &mut self.overlay {
            if *cursor > 0 {
                let idx = value
                    .char_indices()
                    .nth(*cursor - 1)
                    .map(|(i, _)| i)
                    .unwrap_or(value.len());
                value.remove(idx);
                *cursor -= 1;
            }
            return;
        }
        let search = {
            let Some(state) = self.overlay_list_state_mut() else {
                return;
            };
            state.search.pop();
            state.search.clone()
        };
        self.clamp_picker_selection(&search);
    }

    pub fn input_cursor_left(&mut self) {
        if let Some(Overlay::Input { cursor, .. }) = &mut self.overlay {
            *cursor = cursor.saturating_sub(1);
        }
    }

    pub fn input_cursor_right(&mut self) {
        if let Some(Overlay::Input { value, cursor, .. }) = &mut self.overlay {
            *cursor = (*cursor + 1).min(value.chars().count());
        }
    }

    pub fn input_cursor_home(&mut self) {
        if let Some(Overlay::Input { cursor, .. }) = &mut self.overlay {
            *cursor = 0;
        }
    }

    pub fn input_cursor_end(&mut self) {
        if let Some(Overlay::Input { value, cursor, .. }) = &mut self.overlay {
            *cursor = value.chars().count();
        }
    }

    pub fn input_delete_at_cursor(&mut self) {
        if let Some(Overlay::Input { value, cursor, .. }) = &mut self.overlay {
            if let Some((idx, _)) = value.char_indices().nth(*cursor) {
                value.remove(idx);
            }
        }
    }

    pub(super) fn clamp_picker_selection(&mut self, search: &str) {
        let indices = self.picker_filtered_indices(search);
        let Some(state) = self.overlay_list_state_mut() else {
            return;
        };
        if indices.is_empty() {
            state.selected = 0;
            return;
        }
        if state.selected >= indices.len() {
            state.selected = indices.len() - 1;
        }
    }

    pub async fn picker_confirm(&mut self) {
        let Some(overlay) = self.overlay.clone() else {
            return;
        };
        match overlay {
            Overlay::Context(state) => self.confirm_context_picker(state).await,
            Overlay::Namespace(state) => self.confirm_namespace_picker(state).await,
            Overlay::Container {
                pod_name,
                containers,
                state,
                purpose,
            } => {
                self.confirm_container_picker(pod_name, containers, state, purpose)
                    .await
            }
            Overlay::Confirm { action, .. } => {
                self.close_overlay();
                self.run_pending_action(action).await;
            }
            Overlay::Input {
                value,
                purpose,
                extra,
                ..
            } => {
                self.close_overlay();
                self.confirm_input(purpose, value, extra).await;
            }
            Overlay::ActionMenu {
                items, selected, ..
            } => {
                if let Some(item) = items.get(selected) {
                    let action = item.action.clone();
                    self.close_overlay();
                    self.run_pending_action(action).await;
                }
            }
            Overlay::Favorites(state) => self.confirm_favorite_picker(state).await,
            Overlay::EditorPicker(state) => self.confirm_editor_picker(state).await,
            Overlay::PortForwardList { selected } => {
                self.stop_port_forward_at(selected);
            }
            Overlay::Settings { cursor, .. } => {
                self.toggle_settings_item(cursor);
            }
            Overlay::Help => self.close_overlay(),
        }
    }

    pub(super) async fn confirm_container_picker(
        &mut self,
        pod_name: String,
        containers: Vec<String>,
        state: ListPickerState,
        purpose: ContainerPickerPurpose,
    ) {
        let indices = filter_indices(&containers, &state.search);
        let Some(&container_idx) = indices.get(state.selected) else {
            return;
        };
        let container = containers[container_idx].clone();
        self.close_overlay();
        match purpose {
            ContainerPickerPurpose::Logs => {
                self.open_log_view(pod_name, Some(container)).await;
            }
            ContainerPickerPurpose::ExternalLogs => {
                self.spawn_external_pod_logs(&pod_name, Some(container.as_str()));
            }
            ContainerPickerPurpose::Exec => {
                self.pending_external = Some(ExternalRequest::ExecShell {
                    name: pod_name,
                    container: Some(container),
                });
            }
        }
    }

    pub(super) async fn confirm_context_picker(&mut self, state: ListPickerState) {
        let indices = self.filtered_context_indices(&state.search);
        let Some(&context_idx) = indices.get(state.selected) else {
            return;
        };
        let context = self.contexts[context_idx].clone();
        if !context_is_usable(&context) {
            self.error_message = Some(format!(
                "Context \"{context}\" references a missing cluster or user in kubeconfig"
            ));
            self.close_overlay();
            return;
        }

        self.close_overlay();
        self.switch_to_context(context).await;
    }

    pub(super) async fn confirm_namespace_picker(&mut self, state: ListPickerState) {
        let indices = self.filtered_namespace_indices(&state.search);
        let Some(&namespace_idx) = indices.get(state.selected) else {
            return;
        };
        let namespace = self.namespaces[namespace_idx].clone();
        self.close_overlay();
        self.switch_to_namespace(namespace).await;
    }

    pub(super) async fn switch_to_context(&mut self, context: String) {
        if self.busy_soft_refuse() {
            return;
        }
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let kind = self.active_kind;
        let cached_namespaces = self.namespaces_by_context.get(&context).cloned();
        self.status_message = format!("Switching to {context}…");
        self.error_message = None;
        let ctx = context.clone();
        let handle = tokio::spawn(async move {
            switch_context_work(manager, &context, kind, cached_namespaces).await
        });
        self.pending_op = Some(PendingOp::SwitchContext {
            context: ctx,
            handle,
        });
    }

    pub(super) async fn apply_switch_context(
        &mut self,
        context: &str,
        outcome: SwitchContextOutcome,
    ) {
        match outcome {
            Ok(result) => {
                self.context_index = self.contexts.iter().position(|c| c == context).unwrap_or(0);
                self.active_context = context.to_string();
                self.last_snapshot = None;
                self.update_namespace_cache(context, result.namespaces);
                self.namespace_index = result.namespace_index;
                if let Some(manager) = self.manager.clone() {
                    let guard = manager.read().await;
                    self.active_namespace = guard.namespace().to_string();
                }
                self.crd_targets = result.crd_targets;
                self.selected_crd_index = 0;
                if self.active_kind == ResourceKind::Crd && !self.crd_targets.is_empty() {
                    if let Some(manager) = self.manager.clone() {
                        let target = self.crd_targets[0].clone();
                        let mut guard = manager.write().await;
                        guard.set_selected_crd(Some(target));
                    }
                }
                self.selected = 0;
                self.clear_detail();
                self.error_message = None;
                if !self.cluster_tabs.iter().any(|t| t == context) {
                    self.cluster_tabs.push(context.to_string());
                }
                self.fire_plugins(context);
                self.persist_ui_settings();
                self.pull_rows_now().await;
                super::release_free_memory();
                self.status_message = format!("{context} ready");
            }
            Err(err) => {
                self.error_message = Some(err.user_message());
                self.status_message.clear();
            }
        }
    }

    pub(super) async fn switch_to_namespace(&mut self, namespace: String) {
        if self.busy_soft_refuse() {
            return;
        }
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let kind = self.active_kind;
        let ns = namespace.clone();
        self.status_message = format!("Switching to {ns}…");
        self.error_message = None;
        let handle =
            tokio::spawn(async move { switch_namespace_work(manager, &namespace, kind).await });
        self.pending_op = Some(PendingOp::SwitchNamespace {
            namespace: ns,
            handle,
        });
    }

    pub(super) fn apply_switch_namespace(
        &mut self,
        namespace: &str,
        outcome: SwitchNamespaceOutcome,
    ) {
        match outcome {
            Ok(result) => {
                self.active_namespace = namespace.to_string();
                self.last_snapshot = None;
                self.namespace_index = self
                    .namespaces
                    .iter()
                    .position(|n| n == namespace)
                    .unwrap_or(0);
                self.rows = result.rows;
                if self.selected >= self.rows.len() {
                    self.selected = self.rows.len().saturating_sub(1);
                }
                self.clamp_table_selection();
                self.selected = 0;
                self.clear_detail();
                self.error_message = None;
                super::release_free_memory();
                self.status_message = format!("Switched to {namespace}");
            }
            Err(err) => {
                self.error_message = Some(err.user_message());
                self.status_message.clear();
            }
        }
    }

    pub async fn next_crd_target(&mut self) {
        if self.crd_targets.is_empty() {
            return;
        }
        self.selected_crd_index = (self.selected_crd_index + 1) % self.crd_targets.len();
        if let Some(manager) = self.manager.clone() {
            let target = self.crd_targets[self.selected_crd_index].clone();
            let mut guard = manager.write().await;
            guard.set_selected_crd(Some(target));
        }
        self.pull_rows_now().await;
    }
}
