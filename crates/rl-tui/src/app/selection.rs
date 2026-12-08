use super::*;

impl TuiApp {
    pub fn move_selection(&mut self, delta: i32) {
        match self.focus {
            FocusPane::Sidebar => self.move_sidebar(delta),
            FocusPane::Table => self.move_table_selection(delta),
            FocusPane::Detail => self.scroll_detail(delta),
        }
    }

    pub(super) fn move_table_selection(&mut self, delta: i32) {
        let indices = self.filtered_row_indices();
        if indices.is_empty() {
            return;
        }
        let next = self.selected as i32 + delta;
        self.selected = next.clamp(0, indices.len() as i32 - 1) as usize;
        self.detail_scroll = 0;
        let visible = self
            .table_layout
            .map(|l| l.area.height.max(1) as usize)
            .unwrap_or(10);
        self.ensure_table_selection_visible(visible);
    }

    /// Keep `selected` within the visible table body (`visible_rows` data rows).
    pub fn ensure_table_selection_visible(&mut self, visible_rows: usize) {
        let visible = visible_rows.max(1);
        if self.selected < self.table_scroll {
            self.table_scroll = self.selected;
        } else if self.selected >= self.table_scroll.saturating_add(visible) {
            self.table_scroll = self.selected.saturating_sub(visible - 1);
        }
        let max_scroll = self.table_lines.len().saturating_sub(visible);
        self.table_scroll = self.table_scroll.min(max_scroll);
    }

    pub fn scroll_table_by(&mut self, delta: i32, visible_rows: usize) {
        let visible = visible_rows.max(1);
        let max_scroll = self.table_lines.len().saturating_sub(visible);
        if max_scroll == 0 {
            return;
        }
        let next = self.table_scroll as i32 + delta;
        self.table_scroll = next.clamp(0, max_scroll as i32) as usize;
        // Keep the highlight inside the new viewport so the next paint stays put.
        if self.selected < self.table_scroll {
            self.selected = self.table_scroll;
        } else if self.selected >= self.table_scroll.saturating_add(visible) {
            self.selected = self.table_scroll.saturating_add(visible - 1);
        }
        let last = self.table_lines.len().saturating_sub(1);
        self.selected = self.selected.min(last);
        self.focus = FocusPane::Table;
    }

    pub fn table_contains_pos(&self, row: u16, column: u16) -> bool {
        let Some(layout) = self.table_layout else {
            return false;
        };
        // Wheel / hover uses the whole middle panel so scrolling works on header too.
        let area = layout.panel;
        column >= area.x
            && column < area.x.saturating_add(area.width)
            && row >= area.y
            && row < area.y.saturating_add(area.height)
    }

    pub fn table_body_contains_pos(&self, row: u16, column: u16) -> bool {
        let Some(layout) = self.table_layout else {
            return false;
        };
        let area = layout.area;
        column >= area.x
            && column < area.x.saturating_add(area.width)
            && row >= area.y
            && row < area.y.saturating_add(area.height)
    }

    pub fn table_pos_at_terminal(&self, row: u16, column: u16) -> Option<(usize, usize)> {
        let layout = self.table_layout?;
        let area = layout.area;
        if column < area.x
            || column >= area.x.saturating_add(area.width)
            || row < area.y
            || row >= area.y.saturating_add(area.height)
        {
            return None;
        }
        let local_row = (row - area.y) as usize;
        let local_col = (column - area.x) as usize;
        let line = layout.scroll.saturating_add(local_row);
        if self.table_lines.is_empty() {
            return None;
        }
        let line = line.min(self.table_lines.len().saturating_sub(1));
        let text = self.table_lines.get(line).map(|s| s.as_str()).unwrap_or("");
        let col = local_col.min(text.chars().count());
        Some((line, col))
    }

    pub fn begin_screen_selection(&mut self, row: u16, col: u16) {
        self.detail_selection = None;
        self.table_selection = None;
        self.screen_selection = Some(TextSelection {
            start_line: row as usize,
            start_col: col as usize,
            end_line: row as usize,
            end_col: col as usize,
            dragging: true,
        });
    }

    pub fn update_screen_selection(&mut self, row: u16, col: u16) {
        let Some(sel) = self.screen_selection.as_mut() else {
            return;
        };
        if !sel.dragging {
            return;
        }
        sel.end_line = row as usize;
        sel.end_col = col as usize;
    }

    pub fn finish_screen_selection(&mut self) -> bool {
        let Some(sel) = self.screen_selection.as_mut() else {
            return false;
        };
        sel.dragging = false;
        let ((sl, sc), (el, ec)) = sel.normalized();
        if sl == el && sc == ec {
            self.screen_selection = None;
            return false;
        }
        if let Some(text) = self.selected_screen_text() {
            let trimmed = text.trim_end_matches('\n').to_string();
            if trimmed.chars().any(|c| !c.is_whitespace()) {
                match crate::clipboard::copy_text(&trimmed) {
                    Ok(()) => {
                        let preview = if trimmed.chars().count() > 40 {
                            format!("{}…", trimmed.chars().take(40).collect::<String>())
                        } else {
                            trimmed
                        };
                        self.status_message = format!("Copied selection: {preview}");
                        self.error_message = None;
                    }
                    Err(err) => {
                        self.error_message = Some(format!("Clipboard unavailable: {err}"));
                    }
                }
            }
        }
        true
    }

    pub fn clear_screen_selection(&mut self) {
        self.screen_selection = None;
    }

    pub fn selected_screen_text(&self) -> Option<String> {
        let sel = self.screen_selection?;
        let ((sy, sx), (ey, ex)) = sel.normalized();
        if self.screen_cells.is_empty() {
            return None;
        }
        let ey = ey.min(self.screen_cells.len().saturating_sub(1));
        let mut out = String::new();
        for (y, row) in self.screen_cells.iter().enumerate().take(ey + 1).skip(sy) {
            if row.is_empty() {
                if y < ey {
                    out.push('\n');
                }
                continue;
            }
            let max_x = row.len().saturating_sub(1);
            let from = if y == sy { sx.min(max_x) } else { 0 };
            let to = if y == ey { ex.min(max_x) } else { max_x };
            if from <= to {
                for cell in &row[from..=to] {
                    out.push_str(cell);
                }
            }
            if y < ey {
                out.push('\n');
            }
        }
        Some(out)
    }

    /// Copy the name of the currently selected resource.
    pub fn yank_selected_resource_name(&mut self) {
        let Some(idx) = self.selected_row_index() else {
            self.error_message = Some("No resource selected".into());
            return;
        };
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        match crate::clipboard::copy_text(&row.name) {
            Ok(()) => {
                self.status_message = format!("Copied name: {}", row.name);
                self.error_message = None;
            }
            Err(err) => {
                self.error_message = Some(format!("Clipboard unavailable: {err}"));
            }
        }
    }
}
