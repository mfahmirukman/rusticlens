use super::prelude::*;
use super::*;

pub(super) fn draw_detail(frame: &mut Frame, area: Rect, app: &mut TuiApp) {
    let c = colors(app);
    let border_style = if app.focus == FocusPane::Detail {
        Style::default().fg(c.accent)
    } else {
        Style::default().fg(c.muted)
    };
    let focused_marker = if app.focus == FocusPane::Detail {
        "▸ "
    } else {
        ""
    };

    let tab_line = format!(
        "{}Describe{} | {}Events{} | {}Metrics{}",
        if app.detail_tab == DetailTab::Describe {
            "["
        } else {
            " "
        },
        if app.detail_tab == DetailTab::Describe {
            "]"
        } else {
            " "
        },
        if app.detail_tab == DetailTab::Events {
            "["
        } else {
            " "
        },
        if app.detail_tab == DetailTab::Events {
            "]"
        } else {
            " "
        },
        if app.detail_tab == DetailTab::Metrics {
            "["
        } else {
            " "
        },
        if app.detail_tab == DetailTab::Metrics {
            "]"
        } else {
            " "
        },
    );

    let content = app.detail_content();
    let display = if app.detail_loading() && content.is_empty() {
        "Loading…".to_string()
    } else if content.is_empty() {
        "Select a resource and press d to load details.".to_string()
    } else {
        content.to_string()
    };
    let all_lines: Vec<&str> = display.lines().collect();
    let max_line_chars = all_lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0);

    let inner = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(3)])
        .split(area);

    let tabs = Paragraph::new(Line::from(Span::styled(
        tab_line,
        Style::default().fg(c.muted),
    )))
    .block(
        Block::default()
            .borders(Borders::LEFT | Borders::TOP | Borders::RIGHT)
            .border_style(border_style),
    );
    frame.render_widget(tabs, inner[0]);

    let show_search = app.detail_search_visible();
    let approx_width = inner[1].width.saturating_sub(2).max(1) as usize;
    let approx_max_x = max_line_chars.saturating_sub(approx_width);
    let title = if approx_max_x > 0 {
        format!(
            " {focused_marker}Detail · pan {}/{} (./← →/.) ",
            app.detail_scroll_x.min(approx_max_x),
            approx_max_x
        )
    } else {
        format!(" {focused_marker}Detail ")
    };

    let body_block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(border_style);
    let body_inner = body_block.inner(inner[1]);
    let body_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(if show_search { 1 } else { 0 }),
            Constraint::Min(1),
        ])
        .split(body_inner);
    let content_area = body_chunks[1];
    let show_hscroll = max_line_chars > content_area.width.max(1) as usize;
    let text_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),
            Constraint::Length(if show_hscroll { 1 } else { 0 }),
        ])
        .split(content_area);
    let text_area = text_chunks[0];
    let show_vscroll_hint = all_lines.len() > text_area.height.max(1) as usize;
    let text_width = if show_vscroll_hint {
        text_area.width.saturating_sub(1).max(1)
    } else {
        text_area.width.max(1)
    } as usize;
    let visible_height = text_area.height.max(1) as usize;
    let max_scroll = all_lines.len().saturating_sub(visible_height);
    let scroll = (app.detail_scroll as usize).min(max_scroll);
    app.detail_scroll = scroll as u16;
    let max_scroll_x = max_line_chars.saturating_sub(text_width);
    let scroll_x = app.detail_scroll_x.min(max_scroll_x);
    app.detail_scroll_x = scroll_x;
    app.detail_layout = Some(crate::app::DetailLayout {
        panel: area,
        area: text_area,
        hscroll_area: if show_hscroll {
            Some(text_chunks[1])
        } else {
            None
        },
        text_width,
        scroll,
        scroll_x,
    });

    frame.render_widget(body_block, inner[1]);

    if show_search {
        let query = if app.detail_search_query.is_empty() {
            String::new()
        } else {
            app.detail_search_query.clone()
        };
        let marker = if app.detail_search_mode { "▸" } else { " " };
        let match_label = if app.detail_search_query.is_empty() {
            String::new()
        } else if app.detail_match_rows.is_empty() {
            " · no matches".into()
        } else {
            format!(
                " · {}/{}",
                app.detail_match_cursor + 1,
                app.detail_match_rows.len()
            )
        };
        let search_bar = Paragraph::new(Line::from(vec![
            Span::styled(format!("{marker} /"), Style::default().fg(ACCENT)),
            Span::raw(" "),
            Span::styled(query, Style::default().fg(Color::White)),
            Span::styled(match_label, Style::default().fg(MUTED)),
        ]));
        frame.render_widget(search_bar, body_chunks[0]);
    }

    let selection = app.detail_selection;
    let query = app.detail_search_query.clone();
    let current_match = app.detail_current_match_row();
    // Full lines + Paragraph::scroll(y, x) so ratatui owns the horizontal viewport.
    let lines: Vec<Line> = all_lines
        .iter()
        .enumerate()
        .map(|(line_idx, text)| {
            let width = text.chars().count().max(1);
            highlight_detail_line(
                text,
                line_idx,
                selection,
                &query,
                current_match == Some(line_idx),
                0,
                width,
                c,
            )
        })
        .collect();

    frame.render_widget(
        Paragraph::new(lines).scroll((scroll as u16, scroll_x as u16)),
        text_area,
    );

    if show_vscroll_hint || scroll > 0 {
        let scrollbar = Scrollbar::default()
            .orientation(ScrollbarOrientation::VerticalRight)
            .begin_symbol(Some("↑"))
            .end_symbol(Some("↓"));
        let mut scroll_state = ratatui::widgets::ScrollbarState::default()
            .content_length(max_scroll.saturating_add(1))
            .viewport_content_length(1)
            .position(scroll.min(max_scroll));
        frame.render_stateful_widget(scrollbar, text_area, &mut scroll_state);
    }

    if show_hscroll {
        let scrollbar = Scrollbar::default()
            .orientation(ScrollbarOrientation::HorizontalBottom)
            .begin_symbol(Some("←"))
            .end_symbol(Some("→"));
        let mut scroll_state = ratatui::widgets::ScrollbarState::default()
            .content_length(max_scroll_x.saturating_add(1))
            .viewport_content_length(1)
            .position(scroll_x.min(max_scroll_x));
        frame.render_stateful_widget(scrollbar, text_chunks[1], &mut scroll_state);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn highlight_detail_line(
    text: &str,
    line_idx: usize,
    selection: Option<crate::app::DetailSelection>,
    query: &str,
    is_active_match: bool,
    scroll_x: usize,
    width: usize,
    c: crate::theme::ThemeColors,
) -> Line<'static> {
    let chars: Vec<char> = text.chars().collect();
    let end = (scroll_x + width).min(chars.len());
    let start = scroll_x.min(chars.len());
    let window: String = chars[start..end].iter().collect();
    let window_len = end.saturating_sub(start);

    if let Some(sel) = selection {
        let ((sl, sc), (el, ec)) = sel.normalized();
        if line_idx >= sl && line_idx <= el {
            let abs_from = if line_idx == sl {
                sc.min(chars.len())
            } else {
                0
            };
            let abs_to = if line_idx == el {
                ec.min(chars.len()).max(abs_from)
            } else {
                chars.len()
            };
            let from = abs_from.saturating_sub(scroll_x).min(window_len);
            let to = abs_to.saturating_sub(scroll_x).min(window_len);
            if from < to {
                let win_chars: Vec<char> = window.chars().collect();
                let mut spans = Vec::new();
                if from > 0 {
                    spans.push(Span::styled(
                        win_chars[..from].iter().collect::<String>(),
                        Style::default().fg(c.text),
                    ));
                }
                spans.push(Span::styled(
                    win_chars[from..to].iter().collect::<String>(),
                    Style::default()
                        .fg(Color::Black)
                        .bg(c.match_highlight)
                        .add_modifier(Modifier::BOLD),
                ));
                if to < win_chars.len() {
                    spans.push(Span::styled(
                        win_chars[to..].iter().collect::<String>(),
                        Style::default().fg(c.text),
                    ));
                }
                return Line::from(spans);
            }
        }
    }

    if is_active_match {
        return Line::from(Span::styled(
            window,
            Style::default()
                .fg(Color::White)
                .bg(MATCH_ACTIVE)
                .add_modifier(Modifier::BOLD),
        ));
    }

    if query.is_empty() {
        return Line::from(Span::styled(window, Style::default().fg(c.text)));
    }

    // Highlight query hits that intersect the visible window (search absolute, paint relative).
    let q_lower = query.to_lowercase();
    let full_lower = text.to_lowercase();
    let mut spans: Vec<Span> = Vec::new();
    let mut painted = 0usize;
    let mut search_from = 0usize;
    while search_from < full_lower.len() {
        let Some(rel) = full_lower[search_from..].find(&q_lower) else {
            break;
        };
        let byte_start = search_from + rel;
        let byte_end = byte_start + query.len().min(full_lower.len().saturating_sub(byte_start));
        let abs_from = text
            .get(..byte_start)
            .map(|p| p.chars().count())
            .unwrap_or(0);
        let abs_to = text
            .get(..byte_end)
            .map(|p| p.chars().count())
            .unwrap_or(abs_from);
        let vis_from = abs_from.saturating_sub(scroll_x);
        let vis_to = abs_to.saturating_sub(scroll_x);
        if vis_to > painted && vis_from < window_len {
            let from = vis_from.max(painted).min(window_len);
            let to = vis_to.min(window_len);
            if from > painted {
                let slice: String = window.chars().skip(painted).take(from - painted).collect();
                spans.push(Span::styled(slice, Style::default().fg(c.text)));
            }
            if to > from {
                let slice: String = window.chars().skip(from).take(to - from).collect();
                spans.push(Span::styled(
                    slice,
                    Style::default().fg(Color::Black).bg(MATCH_HIGHLIGHT),
                ));
            }
            painted = to.max(painted);
        }
        search_from = byte_end.max(search_from + 1);
        if abs_to <= scroll_x {
            continue;
        }
        if abs_from >= scroll_x + width {
            break;
        }
    }
    if painted < window_len {
        let slice: String = window.chars().skip(painted).collect();
        spans.push(Span::styled(slice, Style::default().fg(c.text)));
    }
    if spans.is_empty() {
        Line::from(Span::styled(window, Style::default().fg(c.text)))
    } else {
        Line::from(spans)
    }
}
