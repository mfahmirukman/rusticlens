use super::detail::highlight_detail_line;
use super::prelude::*;
use super::*;

pub(super) fn draw_table(frame: &mut Frame, area: Rect, app: &mut TuiApp) {
    let c = colors(app);
    let kind = app.active_kind;
    let mut title = if kind == ResourceKind::Crd && app.crd_targets.is_empty() {
        "Custom Resources (no CRDs found)".to_string()
    } else if kind == ResourceKind::Crd {
        "Custom Resources".to_string()
    } else {
        kind.label().to_string()
    };

    if !app.table_filter.is_empty() || app.search_mode {
        let filter = if app.table_filter.is_empty() {
            "_".to_string()
        } else {
            app.table_filter.clone()
        };
        let marker = if app.search_mode { "▸" } else { " " };
        title = format!("{title} {marker} /{filter}");
    }

    let focused = app.focus == FocusPane::Table;
    let border_style = if focused {
        Style::default().fg(c.accent)
    } else {
        Style::default().fg(c.muted)
    };

    let indices = app.filtered_row_indices();
    let count_suffix = if !app.table_filter.is_empty() {
        format!(" ({}/{})", indices.len(), app.rows.len())
    } else {
        String::new()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .title(if focused {
            format!(" ▸ {title}{count_suffix} ")
        } else {
            format!(" {title}{count_suffix} ")
        })
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);
    let header_area = chunks[0];
    let body = chunks[1];
    let visible_height = body.height.max(1) as usize;
    let name_width = name_column_width(kind, body.width as usize);

    app.table_lines = indices
        .iter()
        .map(|row_idx| format_row_line(kind, &app.rows[*row_idx], name_width))
        .collect();

    // Clamp scroll for current list size — never snap back to the selected row here.
    let max_scroll = app.table_lines.len().saturating_sub(visible_height);
    app.table_scroll = app.table_scroll.min(max_scroll);
    app.table_layout = Some(crate::app::TableLayout {
        panel: area,
        area: body,
        scroll: app.table_scroll,
    });

    if app.table_lines.is_empty() {
        frame.render_widget(
            Paragraph::new(if app.rows.is_empty() {
                "No resources found. Press r to refresh."
            } else {
                "No resources match the current filter."
            })
            .style(Style::default().fg(c.muted)),
            inner,
        );
        return;
    }

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            table_header_line(kind, name_width),
            Style::default().fg(c.muted).add_modifier(Modifier::BOLD),
        ))),
        header_area,
    );

    let scroll = app.table_scroll;
    let selection = app.table_selection;
    let lines: Vec<Line> = app
        .table_lines
        .iter()
        .enumerate()
        .skip(scroll)
        .take(visible_height)
        .map(|(line_idx, text)| {
            let mut line = highlight_detail_line(
                text,
                line_idx,
                selection,
                "",
                false,
                0,
                text.chars().count().max(1),
                c,
            );
            if line_idx == app.selected && selection.is_none() {
                line = Line::from(Span::styled(
                    text.clone(),
                    Style::default().fg(c.text).add_modifier(Modifier::REVERSED),
                ));
            }
            line
        })
        .collect();

    frame.render_widget(Paragraph::new(lines), body);

    if app.table_lines.len() > visible_height {
        let scrollbar = Scrollbar::default()
            .orientation(ScrollbarOrientation::VerticalRight)
            .begin_symbol(Some("↑"))
            .end_symbol(Some("↓"));
        // content_length = scroll positions (0..=max_scroll); viewport=1 keeps the thumb
        // small while still letting position=max_scroll land at the track end.
        let mut scroll_state = ratatui::widgets::ScrollbarState::default()
            .content_length(max_scroll.saturating_add(1))
            .viewport_content_length(1)
            .position(scroll);
        frame.render_stateful_widget(scrollbar, body, &mut scroll_state);
    }
}

fn table_header_line(kind: ResourceKind, name_width: usize) -> String {
    match kind {
        ResourceKind::Pod => format!(
            "{} {} {} {} {}",
            fit("Name", name_width),
            fit("Ready", 7),
            fit("Status", 12),
            fit("Restarts", 8),
            fit("Age", 6),
        ),
        ResourceKind::Deployment => format!(
            "{} {} {} {} {}",
            fit("Name", name_width),
            fit("Ready", 8),
            fit("Up-to-date", 10),
            fit("Available", 9),
            fit("Age", 6),
        ),
        ResourceKind::CronJob => format!(
            "{} {} {} {} {}",
            fit("Name", name_width),
            fit("Schedule", 14),
            fit("Suspended", 9),
            fit("Active", 6),
            fit("Age", 6),
        ),
        _ => format!(
            "{} {} {} {}",
            fit("Name", name_width),
            fit("Ready", 8),
            fit("Status", 14),
            fit("Age", 6),
        ),
    }
}

fn format_row_line(kind: ResourceKind, row: &rl_core::ResourceRow, name_width: usize) -> String {
    match kind {
        ResourceKind::Pod => format!(
            "{} {} {} {} {}",
            fit(&row.name, name_width),
            fit(&row.ready, 7),
            fit(&row.status, 12),
            fit(&row.restarts, 8),
            fit(&row.age, 6),
        ),
        ResourceKind::Deployment => format!(
            "{} {} {} {} {}",
            fit(&row.name, name_width),
            fit(&row.ready, 8),
            fit(&row.up_to_date, 10),
            fit(&row.active, 9),
            fit(&row.age, 6),
        ),
        ResourceKind::CronJob => format!(
            "{} {} {} {} {}",
            fit(&row.name, name_width),
            fit(&row.schedule, 14),
            fit(&row.resumed, 9),
            fit(&row.active, 6),
            fit(&row.age, 6),
        ),
        _ => format!(
            "{} {} {} {}",
            fit(&row.name, name_width),
            fit(&row.ready, 8),
            fit(&row.status, 14),
            fit(&row.age, 6),
        ),
    }
}

/// Remaining width for the Name column after fixed columns + gaps.
fn name_column_width(kind: ResourceKind, total: usize) -> usize {
    let fixed = match kind {
        ResourceKind::Pod => 7 + 12 + 8 + 6 + 4, // gaps
        ResourceKind::Deployment => 8 + 10 + 9 + 6 + 4,
        ResourceKind::CronJob => 14 + 9 + 6 + 6 + 4,
        _ => 8 + 14 + 6 + 3,
    };
    total.saturating_sub(fixed).max(12)
}

fn fit(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= width {
        let mut out: String = chars.into_iter().collect();
        while out.chars().count() < width {
            out.push(' ');
        }
        out
    } else if width == 1 {
        "…".to_string()
    } else {
        let mut out: String = chars.into_iter().take(width - 1).collect();
        out.push('…');
        out
    }
}
