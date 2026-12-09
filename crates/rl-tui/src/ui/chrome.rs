use super::detail::draw_detail;
use super::prelude::*;
use super::table::draw_table;
use super::*;

pub(super) fn draw_cluster_tabs(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let c = colors(app);
    let active = if app.active_context.is_empty() {
        None
    } else {
        Some(app.active_context.as_str())
    };
    let mut spans = Vec::new();
    for tab in &app.cluster_tabs {
        let selected = active == Some(tab.as_str());
        spans.push(Span::styled(
            format!(" {tab} "),
            if selected {
                Style::default()
                    .fg(c.accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(c.muted)
            },
        ));
        spans.push(Span::styled("│", Style::default().fg(c.muted)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

pub(super) fn draw_header(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let c = colors(app);
    let (context, namespace, kind_label, count) = match &app.connection {
        ConnectionState::Connected => (
            if app.active_context.is_empty() {
                None
            } else {
                Some(app.active_context.clone())
            },
            if app.active_namespace.is_empty() {
                None
            } else {
                Some(app.active_namespace.clone())
            },
            Some(app.active_kind.label()),
            Some(app.rows.len()),
        ),
        ConnectionState::Disconnected | ConnectionState::Connecting => (None, None, None, None),
        ConnectionState::Failed(_) => (None, None, None, None),
    };

    let mut spans = vec![Span::styled(
        " rusticlens-tui ",
        Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
    )];

    if let Some(ctx) = context {
        spans.push(Span::raw(" | "));
        spans.push(Span::styled(ctx, Style::default().fg(c.text)));
    }
    if let Some(ns) = namespace {
        spans.push(Span::raw(" / "));
        spans.push(Span::styled(ns, Style::default().fg(Color::White)));
    }
    if let Some(kind) = kind_label {
        spans.push(Span::raw(" — "));
        spans.push(Span::styled(kind, Style::default().fg(ACCENT)));
    }
    if let Some(n) = count {
        spans.push(Span::raw(format!(" ({n})")));
    }
    if let Some(err) = &app.error_message {
        spans.push(Span::raw(" | "));
        spans.push(Span::styled(err.clone(), Style::default().fg(c.error)));
    } else if !app.status_message.is_empty() {
        spans.push(Span::raw(" | "));
        spans.push(Span::styled(
            app.status_message.clone(),
            Style::default().fg(c.muted),
        ));
    }

    let header = Paragraph::new(Line::from(spans))
        .block(Block::default().borders(Borders::ALL).title(" Status "));
    frame.render_widget(header, area);
}

pub(super) fn draw_center_message(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    subtitle: Option<&str>,
    app: &TuiApp,
) {
    let c = colors(app);
    let mut lines = vec![Line::from(Span::styled(
        title,
        Style::default().fg(c.text).add_modifier(Modifier::BOLD),
    ))];
    if let Some(sub) = subtitle {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(sub, Style::default().fg(c.muted))));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Press r to retry, q to quit",
        Style::default().fg(MUTED),
    )));

    let msg =
        Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" rusticlens "));
    frame.render_widget(msg, area);
}

pub(super) fn draw_main_panels(frame: &mut Frame, area: Rect, app: &mut TuiApp) {
    let show_detail = app.detail_panel_visible();

    const COMPACT_MIN_WIDTH: u16 = 110;
    let compact = area.width < COMPACT_MIN_WIDTH;

    // Zoom: the focused pane owns the whole window. On by default for narrow
    // terminals (phones, split panes), toggled with `z` elsewhere.
    if app.zoomed.unwrap_or(compact) {
        app.detail_layout = None;
        app.table_layout = None;
        match app.focus {
            FocusPane::Sidebar => draw_sidebar(frame, area, app),
            FocusPane::Detail if show_detail => draw_detail(frame, area, app),
            _ => draw_table(frame, area, app),
        }
        return;
    }

    // Zoom overridden off on a narrow terminal: still give detail the full width
    // rather than squeezing it into a ~30-col third column.
    if show_detail && compact {
        app.focus = FocusPane::Detail;
        app.table_layout = None;
        draw_detail(frame, area, app);
        return;
    }

    let sidebar_w = if compact { 5 } else { 22 };
    let chunks = if show_detail {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(sidebar_w),
                Constraint::Percentage(55),
                Constraint::Percentage(45),
            ])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(sidebar_w), Constraint::Min(1)])
            .split(area)
    };

    if compact {
        draw_sidebar_compact(frame, chunks[0], app);
    } else {
        draw_sidebar(frame, chunks[0], app);
    }
    draw_table(frame, chunks[1], app);
    if show_detail && chunks.len() > 2 {
        draw_detail(frame, chunks[2], app);
    } else {
        app.detail_layout = None;
    }
}

/// Two-character navigation codes for the compact (phone) sidebar.
fn kind_short(kind: ResourceKind) -> &'static str {
    match kind {
        ResourceKind::Pod => "Po",
        ResourceKind::Deployment => "De",
        ResourceKind::StatefulSet => "St",
        ResourceKind::DaemonSet => "Ds",
        ResourceKind::ReplicaSet => "Rs",
        ResourceKind::Job => "Jo",
        ResourceKind::CronJob => "CJ",
        ResourceKind::HorizontalPodAutoscaler => "HP",
        ResourceKind::Service => "Sv",
        ResourceKind::Ingress => "In",
        ResourceKind::NetworkPolicy => "NP",
        ResourceKind::PersistentVolumeClaim => "PV",
        ResourceKind::StorageClass => "SC",
        ResourceKind::Role => "Ro",
        ResourceKind::RoleBinding => "RB",
        ResourceKind::ClusterRole => "CR",
        ResourceKind::ClusterRoleBinding => "CB",
        ResourceKind::ConfigMap => "CM",
        ResourceKind::Secret => "Se",
        ResourceKind::Namespace => "Ns",
        ResourceKind::Node => "No",
        ResourceKind::Crd => "Cu",
        ResourceKind::HelmRelease => "He",
    }
}

/// Icon-sized navigation strip used when the terminal is too narrow for labels.
/// Scrolls to keep the active kind visible; full names remain in the table title.
fn draw_sidebar_compact(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let focus_style = if app.focus == FocusPane::Sidebar {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(MUTED)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(focus_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let kinds = sidebar_kinds();
    let active = kinds
        .iter()
        .position(|k| *k == app.active_kind)
        .unwrap_or(0);
    let visible = inner.height as usize;
    let offset = if active >= visible {
        active + 1 - visible
    } else {
        0
    };

    let lines: Vec<Line> = kinds
        .iter()
        .skip(offset)
        .take(visible)
        .map(|&kind| {
            let is_active = app.active_kind == kind;
            let is_selected =
                app.focus == FocusPane::Sidebar && app.sidebar_index == kind_sidebar_index(kind);
            let mut style = if is_active {
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            if is_selected {
                style = style.add_modifier(Modifier::REVERSED);
            }
            let marker = if is_active { "▸" } else { " " };
            Line::from(Span::styled(format!("{marker}{}", kind_short(kind)), style))
        })
        .collect();

    frame.render_widget(Paragraph::new(lines), inner);
}

pub(super) fn draw_footer(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let c = colors(app);
    let help = if app.overlay_open() {
        match &app.overlay {
            Some(Overlay::Confirm { .. }) => "Enter confirm | Esc cancel",
            Some(Overlay::Input { .. }) => {
                "type value | ←/→ cursor | Home/End | Enter confirm | Esc cancel"
            }
            Some(Overlay::Help) => "Esc/Enter close | ? open anytime",
            Some(Overlay::Settings { .. }) => {
                "↑/↓ move | Enter toggle/add | d delete path | Esc close"
            }
            Some(Overlay::PortForwardList { .. }) => "↑/↓ | Enter stop | Esc close",
            _ => "↑/↓ move | Enter select | Esc cancel | type to filter",
        }
    } else if app.detail_search_mode {
        "type to search detail | Enter done | Esc clear/close | then n/N matches"
    } else if app.search_mode {
        "type to filter by name | Enter done | Esc clear/close"
    } else if app.view_mode == ViewMode::Overview {
        "o close overview | r refresh | ? help | q quit"
    } else {
        match &app.connection {
            ConnectionState::Connected => {
                if app.focus == FocusPane::Detail {
                    "q quit | Esc close | wheel=vert · Shift/Alt/Ctrl+wheel=pan · ←/→ | / find"
                } else if app.detail_panel_visible() {
                    "q quit | / filter | Esc close detail | Shift+wheel pan | d reload | ? help"
                } else {
                    "q quit | / filter | d describe | ? help | m actions"
                }
            }
            ConnectionState::Disconnected | ConnectionState::Connecting => {
                "q quit (abort connect) | waiting for kube..."
            }
            ConnectionState::Failed(_) => "q quit | r retry connect",
        }
    };

    let focus = match app.focus {
        FocusPane::Sidebar => "sidebar",
        FocusPane::Table => "table",
        FocusPane::Detail => "detail",
    };

    let connected = matches!(app.connection, ConnectionState::Connected);
    let mut spans: Vec<Span> = Vec::new();
    if connected && !app.overlay_open() {
        // Front-loaded so narrow terminals never truncate the focus indicator.
        spans.push(Span::styled("▸ ", Style::default().fg(c.accent)));
        spans.push(Span::styled(
            focus,
            Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
        ));
        if app.zoomed.unwrap_or(app.last_width < 110) {
            spans.push(Span::styled(" ⤢", Style::default().fg(c.accent)));
        }
        spans.push(Span::styled(" │ ", Style::default().fg(c.muted)));
    }
    let mut text = help.to_string();
    if !app.port_forward_entries.is_empty() {
        text.push_str(&format!(" | PF:{}", app.port_forward_entries.len()));
    }
    if !app.notifications.is_empty() {
        text.push_str(&format!(" | [!{}]", app.notifications.len()));
    }
    spans.push(Span::styled(text, Style::default().fg(c.muted)));

    let footer = Paragraph::new(Line::from(spans));
    frame.render_widget(footer, area);
}
fn draw_sidebar(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let mut lines: Vec<Line> = Vec::new();

    for category in [
        ResourceCategory::Workloads,
        ResourceCategory::Network,
        ResourceCategory::Storage,
        ResourceCategory::Access,
        ResourceCategory::Config,
        ResourceCategory::Cluster,
        ResourceCategory::Custom,
    ] {
        lines.push(Line::from(Span::styled(
            category_title(category),
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        )));

        for kind in kinds_in_category(category) {
            let active = app.active_kind == kind;
            let sidebar_selected =
                app.focus == FocusPane::Sidebar && app.sidebar_index == kind_sidebar_index(kind);

            let mut style = if active {
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            if sidebar_selected {
                style = style.add_modifier(Modifier::REVERSED);
            }

            let prefix = if active { "▸ " } else { "  " };
            lines.push(Line::from(Span::styled(
                format!("{prefix}{}", kind.label()),
                style,
            )));
        }
    }

    // Helm releases (GUI has separate Helm section)
    lines.push(Line::from(Span::styled(
        "Helm",
        Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
    )));
    let helm_active = app.active_kind == ResourceKind::HelmRelease;
    let helm_selected = app.focus == FocusPane::Sidebar
        && app.sidebar_index == kind_sidebar_index(ResourceKind::HelmRelease);
    let mut helm_style = if helm_active {
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    if helm_selected {
        helm_style = helm_style.add_modifier(Modifier::REVERSED);
    }
    let helm_prefix = if helm_active { "▸ " } else { "  " };
    lines.push(Line::from(Span::styled(
        format!("{helm_prefix}Helm Releases"),
        helm_style,
    )));

    if app.active_kind == ResourceKind::Crd && !app.crd_targets.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "CRD type",
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        )));
        for (idx, target) in app.crd_targets.iter().enumerate() {
            let selected = idx == app.selected_crd_index;
            let style = if selected {
                Style::default().fg(ACCENT).add_modifier(Modifier::REVERSED)
            } else {
                Style::default().fg(Color::White)
            };
            lines.push(Line::from(Span::styled(
                format!("  {}", target.display_name),
                style,
            )));
        }
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .title(if app.focus == FocusPane::Sidebar {
            " ▸ Navigation "
        } else {
            " Navigation "
        })
        .border_style(if app.focus == FocusPane::Sidebar {
            Style::default().fg(ACCENT)
        } else {
            Style::default().fg(MUTED)
        });

    let paragraph = Paragraph::new(lines).block(block);
    frame.render_widget(paragraph, area);
}
