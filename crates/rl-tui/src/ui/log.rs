use super::prelude::*;

pub(super) fn draw_log_view(frame: &mut Frame, area: Rect, app: &mut TuiApp) {
    let show_search = app
        .log_view
        .as_ref()
        .is_some_and(|log| log.search_mode || !log.search_query.is_empty());
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(if show_search { 2 } else { 0 }),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(area);

    let body_area = chunks[2];
    let footer_area = chunks[3];
    let body_height = body_area.height as usize;

    let Some(log) = app.log_view.as_ref() else {
        return;
    };

    let container = log.container.as_deref().unwrap_or("default");
    let namespace = if app.active_namespace.is_empty() {
        "?"
    } else {
        app.active_namespace.as_str()
    };
    let follow_label = if log.follow { "on" } else { "off" };
    let match_label = if log.search_query.is_empty() {
        String::new()
    } else if log.match_rows.is_empty() {
        " | no matches".to_string()
    } else {
        format!(" | match {}/{}", log.match_cursor + 1, log.match_rows.len())
    };

    let title = if log.pod_name.starts_with("svc/") {
        format!(
            " {} / {} | {} lines | follow: {follow_label}{match_label} ",
            namespace,
            log.pod_name,
            log.lines.len()
        )
    } else {
        format!(
            " {} / {} — container: {} | {} lines | follow: {follow_label}{match_label} ",
            namespace,
            log.pod_name,
            container,
            log.lines.len()
        )
    };

    let mut header_spans = vec![Span::styled(
        title,
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )];
    if let Some(err) = &log.error {
        header_spans.push(Span::raw(" | "));
        header_spans.push(Span::styled(err.clone(), Style::default().fg(ERROR)));
    }

    let panel_title = if log.pod_name.starts_with("svc/") {
        " Service pod logs "
    } else {
        " Pod logs "
    };
    let header = Paragraph::new(Line::from(header_spans))
        .block(Block::default().borders(Borders::ALL).title(panel_title));
    frame.render_widget(header, chunks[0]);

    if show_search {
        let query = if log.search_query.is_empty() {
            "_".to_string()
        } else {
            log.search_query.clone()
        };
        let marker = if log.search_mode { "▸" } else { " " };
        let search_bar = Paragraph::new(Line::from(vec![
            Span::styled(format!("{marker} /"), Style::default().fg(ACCENT)),
            Span::raw(" "),
            Span::styled(query, Style::default().fg(Color::White)),
        ]));
        frame.render_widget(search_bar, chunks[1]);
    }

    app.prepare_log_view(body_height, body_area.width.max(1) as usize);
    let show_scrollbar = app
        .log_view
        .as_ref()
        .is_some_and(|log| log.wrapped_lines().len() > body_height);
    let content_width = if show_scrollbar {
        body_area.width.saturating_sub(1).max(1) as usize
    } else {
        body_area.width.max(1) as usize
    };
    if app
        .log_view
        .as_ref()
        .is_some_and(|log| log.wrap_width != content_width)
    {
        app.prepare_log_view(body_height, content_width);
    }

    let Some(log) = app.log_view.as_ref() else {
        return;
    };
    let wrapped = log.wrapped_lines();
    let visible_height = body_height;
    let scroll = log.scroll.min(wrapped.len().saturating_sub(visible_height));
    let current_match_row = log.current_match_row();
    let log_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(if show_scrollbar { 1 } else { 0 }),
        ])
        .split(body_area);
    let log_area = log_chunks[0];
    app.log_layout = Some(crate::app::LogViewLayout {
        area: log_area,
        scroll,
    });

    let highlight_source = log.highlight_source;
    let visible: Vec<Line> = if wrapped.is_empty() {
        vec![Line::from(Span::styled(
            "Waiting for log output…",
            Style::default().fg(MUTED),
        ))]
    } else {
        wrapped
            .iter()
            .enumerate()
            .skip(scroll)
            .take(visible_height)
            .map(|(row_idx, line)| {
                let is_active = current_match_row == Some(row_idx);
                let is_yanked = highlight_source
                    .is_some_and(|src| log.source_line_for_wrapped_row(row_idx) == src);
                highlight_log_line(line, &log.search_query, is_active, is_yanked)
            })
            .collect()
    };

    // No side borders — box-drawing chars break terminal mouse line selection.
    let body = Paragraph::new(visible);
    frame.render_widget(body, log_area);

    if show_scrollbar {
        let max_scroll = wrapped.len().saturating_sub(visible_height);
        let scrollbar = Scrollbar::default()
            .orientation(ScrollbarOrientation::VerticalRight)
            .begin_symbol(Some("↑"))
            .end_symbol(Some("↓"));
        let mut scroll_state = ratatui::widgets::ScrollbarState::default()
            .content_length(max_scroll.saturating_add(1))
            .viewport_content_length(1)
            .position(scroll.min(max_scroll));
        frame.render_stateful_widget(scrollbar, log_chunks[1], &mut scroll_state);
    }

    let footer_text = if log.search_mode {
        "type search | Enter find | Esc clear/close search"
    } else {
        "Esc/q close | / search | n/N match | ↑/↓ scroll | f follow | click focus | y/Ctrl+C/right-click/double-click copy line"
    };
    let footer = Paragraph::new(footer_text).style(Style::default().fg(MUTED));
    frame.render_widget(footer, footer_area);
}

pub(super) fn highlight_log_line(
    line: &str,
    query: &str,
    is_active_row: bool,
    is_yanked_row: bool,
) -> Line<'static> {
    if is_yanked_row {
        return Line::from(Span::styled(
            line.to_string(),
            Style::default().fg(Color::White).bg(YANK_HIGHLIGHT),
        ));
    }

    if query.is_empty() {
        let style = if is_active_row {
            Style::default()
                .fg(Color::White)
                .bg(MATCH_ACTIVE)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        return Line::from(Span::styled(line.to_string(), style));
    }

    let q_lower = query.to_lowercase();
    let mut spans: Vec<Span> = Vec::new();
    let mut remaining = line;

    while !remaining.is_empty() {
        let rem_lower = remaining.to_lowercase();
        let Some(pos) = rem_lower.find(&q_lower) else {
            spans.push(Span::raw(remaining.to_string()));
            break;
        };
        if pos > 0 {
            spans.push(Span::raw(remaining[..pos].to_string()));
        }
        let match_len = query.len().min(remaining.len().saturating_sub(pos));
        let matched = remaining[pos..pos + match_len].to_string();
        let mut hit_style = Style::default().fg(Color::Black).bg(MATCH_HIGHLIGHT);
        if is_active_row {
            hit_style = hit_style.add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(matched, hit_style));
        remaining = &remaining[pos + match_len..];
    }

    if is_active_row {
        return Line::from(Span::styled(
            line.to_string(),
            Style::default()
                .fg(Color::White)
                .bg(MATCH_ACTIVE)
                .add_modifier(Modifier::BOLD),
        ));
    }

    Line::from(spans)
}
