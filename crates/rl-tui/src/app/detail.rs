use super::*;

impl TuiApp {
    pub fn set_detail_tab(&mut self, tab: DetailTab) {
        self.detail_tab = tab;
        self.detail_scroll = 0;
        self.detail_scroll_x = 0;
        self.detail_selection = None;
        self.recompute_detail_matches();
        self.scroll_detail_to_current_match();
    }

    /// Right-hand Describe/Events/Metrics pane — hidden until `d` loads content.
    pub fn detail_panel_visible(&self) -> bool {
        self.detail_loading()
            || !self.detail_yaml.is_empty()
            || !self.detail_events.is_empty()
            || !self.detail_metrics.is_empty()
    }

    pub fn detail_loading(&self) -> bool {
        matches!(self.pending_op, Some(PendingOp::LoadDetail { .. }))
    }

    pub fn close_detail_panel(&mut self) {
        self.clear_detail();
    }

    pub(super) fn clear_detail(&mut self) {
        self.detail_yaml.clear();
        self.detail_events.clear();
        self.detail_metrics.clear();
        self.detail_scroll = 0;
        self.detail_scroll_x = 0;
        self.detail_selection = None;
        self.clear_detail_search();
        self.detail_layout = None;
        if self.focus == FocusPane::Detail {
            self.focus = FocusPane::Table;
        }
    }

    pub fn detail_search_active(&self) -> bool {
        self.detail_search_mode
    }

    pub fn detail_search_visible(&self) -> bool {
        self.detail_search_mode || !self.detail_search_query.is_empty()
    }

    pub fn enter_detail_search(&mut self) {
        if !self.detail_panel_visible() {
            return;
        }
        self.focus = FocusPane::Detail;
        self.detail_search_mode = true;
        self.detail_selection = None;
    }

    pub fn exit_detail_search(&mut self) {
        self.detail_search_mode = false;
        self.recompute_detail_matches();
        self.scroll_detail_to_current_match();
    }

    pub fn clear_detail_search(&mut self) {
        self.detail_search_query.clear();
        self.detail_match_rows.clear();
        self.detail_match_cursor = 0;
        self.detail_search_mode = false;
    }

    pub fn detail_search_push_char(&mut self, ch: char) {
        self.detail_search_query.push(ch);
        self.detail_match_cursor = 0;
        self.recompute_detail_matches();
        self.scroll_detail_to_current_match();
    }

    pub fn detail_search_backspace(&mut self) {
        self.detail_search_query.pop();
        self.detail_match_cursor = 0;
        self.recompute_detail_matches();
        self.scroll_detail_to_current_match();
    }

    pub fn detail_next_match(&mut self) {
        if self.detail_match_rows.is_empty() {
            return;
        }
        self.detail_match_cursor = (self.detail_match_cursor + 1) % self.detail_match_rows.len();
        self.scroll_detail_to_current_match();
    }

    pub fn detail_prev_match(&mut self) {
        if self.detail_match_rows.is_empty() {
            return;
        }
        self.detail_match_cursor = if self.detail_match_cursor == 0 {
            self.detail_match_rows.len() - 1
        } else {
            self.detail_match_cursor - 1
        };
        self.scroll_detail_to_current_match();
    }

    pub fn detail_current_match_row(&self) -> Option<usize> {
        self.detail_match_rows
            .get(self.detail_match_cursor)
            .copied()
    }

    pub(super) fn recompute_detail_matches(&mut self) {
        self.detail_match_rows =
            find_detail_match_rows(self.detail_content(), &self.detail_search_query);
        if self.detail_match_cursor >= self.detail_match_rows.len() {
            self.detail_match_cursor = 0;
        }
    }

    pub(super) fn scroll_detail_to_current_match(&mut self) {
        let Some(&row) = self.detail_match_rows.get(self.detail_match_cursor) else {
            return;
        };
        let visible = self
            .detail_layout
            .map(|l| (l.area.height as usize).max(1))
            .unwrap_or(10);
        let scroll = self.detail_scroll as usize;
        if row < scroll {
            self.detail_scroll = row as u16;
        } else if row >= scroll.saturating_add(visible) {
            self.detail_scroll = row.saturating_sub(visible / 2) as u16;
        }

        if self.detail_search_query.is_empty() {
            return;
        }
        let Some(line) = self.detail_content().lines().nth(row) else {
            return;
        };
        let q = self.detail_search_query.to_lowercase();
        let Some(col) = line.to_lowercase().find(&q) else {
            return;
        };
        // `find` is byte-based on lowercased UTF-8; convert to char index.
        let col = line
            .get(..col)
            .map(|prefix| prefix.chars().count())
            .unwrap_or(0);
        let width = self
            .detail_layout
            .map(|l| l.text_width.max(1))
            .unwrap_or(40);
        if col < self.detail_scroll_x {
            self.detail_scroll_x = col;
        } else if col >= self.detail_scroll_x.saturating_add(width) {
            self.detail_scroll_x = col.saturating_sub(width / 2);
        }
        self.detail_scroll_x = self.detail_scroll_x.min(self.detail_max_scroll_x(width));
    }

    pub fn detail_content(&self) -> &str {
        match self.detail_tab {
            DetailTab::Describe => &self.detail_yaml,
            DetailTab::Events => &self.detail_events,
            DetailTab::Metrics => &self.detail_metrics,
        }
    }

    pub fn scroll_detail_by(&mut self, delta: i32) {
        self.scroll_detail(delta);
    }

    pub fn detail_contains_pos(&self, row: u16, column: u16) -> bool {
        let Some(layout) = self.detail_layout else {
            return false;
        };
        let area = layout.panel;
        column >= area.x
            && column < area.x.saturating_add(area.width)
            && row >= area.y
            && row < area.y.saturating_add(area.height)
    }

    pub fn detail_hscroll_contains_pos(&self, row: u16, column: u16) -> bool {
        let Some(area) = self.detail_layout.and_then(|l| l.hscroll_area) else {
            return false;
        };
        column >= area.x
            && column < area.x.saturating_add(area.width)
            && row >= area.y
            && row < area.y.saturating_add(area.height)
    }

    pub async fn load_detail(&mut self) {
        let Some(manager) = self.manager.clone() else {
            return;
        };
        let Some(row_idx) = self.selected_row_index() else {
            self.error_message = Some("No resource selected".into());
            return;
        };
        let Some(row) = self.rows.get(row_idx).cloned() else {
            self.error_message = Some("No resource selected".into());
            return;
        };

        self.error_message = None;
        let kind = self.active_kind;
        let tab = self.detail_tab;
        self.status_message = format!("Loading {tab:?}…");
        let work_name = row.name.clone();
        let handle =
            tokio::spawn(async move { load_detail_work(manager, kind, &work_name, tab).await });
        self.pending_op = Some(PendingOp::LoadDetail { handle });
    }

    pub(super) fn apply_load_detail(&mut self, outcome: LoadDetailOutcome) {
        match outcome {
            Ok(LoadDetailResult::Describe(yaml)) => {
                self.detail_yaml = yaml;
            }
            Ok(LoadDetailResult::Events(text)) => {
                self.detail_events = text;
            }
            Ok(LoadDetailResult::Metrics(text)) => {
                self.detail_metrics = text;
            }
            Err(err) => {
                let msg = err.user_message();
                match self.detail_tab {
                    DetailTab::Describe => self.detail_yaml = msg,
                    DetailTab::Events => self.detail_events = msg,
                    DetailTab::Metrics => self.detail_metrics = msg,
                }
            }
        }
        self.detail_scroll = 0;
        self.detail_scroll_x = 0;
        self.recompute_detail_matches();
        self.scroll_detail_to_current_match();
        self.focus = FocusPane::Detail;
        self.status_message.clear();
    }
}
