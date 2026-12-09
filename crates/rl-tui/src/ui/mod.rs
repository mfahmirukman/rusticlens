//! Rendering: split into focused modules (chrome, table, detail, log, overlays, overview).

mod chrome;
mod detail;
mod log;
mod overlays;
mod overview;
mod prelude;
mod table;

use chrome::{draw_center_message, draw_cluster_tabs, draw_footer, draw_header, draw_main_panels};
use log::draw_log_view;
use overlays::draw_overlay;
use overview::draw_overview;
use prelude::*;

pub(super) fn colors(app: &TuiApp) -> ThemeColors {
    ThemeColors::for_mode(app.theme_mode)
}
pub fn draw(frame: &mut Frame, app: &mut TuiApp) {
    let area = frame.area();
    app.last_width = area.width;
    // Wipe the whole frame first so shrinks / view switches cannot leave ghost panels.
    frame.render_widget(Clear, area);

    if app.log_view.is_some() {
        draw_log_view(frame, area, app);
        capture_and_paint_selection(frame, app);
        return;
    }

    let tab_h = if app.cluster_tabs.len() > 1 { 1 } else { 0 };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(tab_h),
            Constraint::Min(8),
            Constraint::Length(2),
        ])
        .split(area);

    draw_header(frame, chunks[0], app);
    if tab_h > 0 {
        draw_cluster_tabs(frame, chunks[1], app);
    }

    let main = chunks[2];
    let footer = chunks[3];

    match &app.connection {
        ConnectionState::Disconnected | ConnectionState::Connecting => draw_center_message(
            frame,
            main,
            "Connecting to cluster...",
            Some("Ensure kubeconfig is valid. For Teleport, run `tsh login` first."),
            app,
        ),
        ConnectionState::Failed(msg) => {
            let msg = msg.clone();
            draw_center_message(frame, main, "Failed to connect", Some(&msg), app)
        }
        ConnectionState::Connected if app.view_mode == ViewMode::Overview => {
            app.detail_layout = None;
            app.table_layout = None;
            draw_overview(frame, main, app)
        }
        ConnectionState::Connected => draw_main_panels(frame, main, app),
    }

    draw_footer(frame, footer, app);

    if let Some(overlay) = app.overlay.clone() {
        draw_overlay(frame, area, app, &overlay);
    }

    capture_and_paint_selection(frame, app);
}

/// Snapshot the rendered frame and overlay a drag-selection highlight so any
/// on-screen text (header, sidebar, table, detail, overlays, logs) can be copied.
pub fn capture_and_paint_selection(frame: &mut Frame, app: &mut TuiApp) {
    let area = frame.area();
    // Only snapshot the screen while a selection exists. The old code allocated
    // a String for every cell on every frame even when nothing was selected.
    let Some(sel) = app.screen_selection else {
        app.screen_cells.clear();
        return;
    };
    let buf = frame.buffer_mut();
    let mut cells = Vec::with_capacity(area.height as usize);
    for y in area.top()..area.bottom() {
        let mut row = Vec::with_capacity(area.width as usize);
        for x in area.left()..area.right() {
            let symbol = buf
                .cell((x, y))
                .map(|c| c.symbol().to_string())
                .unwrap_or_default();
            row.push(symbol);
        }
        cells.push(row);
    }
    app.screen_cells = cells;

    let ((sy, sx), (ey, ex)) = sel.normalized();
    let c = colors(app);
    let style = Style::default()
        .fg(Color::Black)
        .bg(c.match_highlight)
        .add_modifier(Modifier::BOLD);
    let max_y = area.height.saturating_sub(1) as usize;
    let max_x = area.width.saturating_sub(1) as usize;
    let ey = ey.min(max_y);
    let sy = sy.min(max_y);
    for y in sy..=ey {
        let from = if y == sy { sx.min(max_x) } else { 0 };
        let to = if y == ey { ex.min(max_x) } else { max_x };
        if from > to {
            continue;
        }
        for x in from..=to {
            let px = x as u16 + area.left();
            let py = y as u16 + area.top();
            if let Some(cell) = buf.cell_mut((px, py)) {
                cell.set_style(style);
            }
        }
    }
}
pub(super) fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

pub(super) fn category_title(category: ResourceCategory) -> &'static str {
    match category {
        ResourceCategory::Workloads => "Workloads",
        ResourceCategory::Network => "Network",
        ResourceCategory::Storage => "Storage",
        ResourceCategory::Access => "Access",
        ResourceCategory::Config => "Config",
        ResourceCategory::Cluster => "Cluster",
        ResourceCategory::Custom => "Custom",
    }
}

pub(super) fn kinds_in_category(category: ResourceCategory) -> Vec<ResourceKind> {
    ResourceKind::ALL
        .into_iter()
        .filter(|k| k.category() == category && *k != ResourceKind::HelmRelease)
        .collect()
}

/// Kinds in the exact order they render in the sidebar (categories top→bottom, then
/// Helm appended last). Navigation (`move_sidebar`/`next_kind`/`prev_kind`/
/// `kind_sidebar_index`) MUST use this — not `ResourceKind::ALL` — so arrow keys
/// match what's on screen. `ALL` differs (Helm before Crd) and causes the
/// Nodes↓→Helm(jumps to bottom)→↓→Custom(jumps up) bug.
pub fn sidebar_kinds() -> &'static [ResourceKind] {
    static SIDEBAR: &[ResourceKind] = &[
        ResourceKind::Pod,
        ResourceKind::Deployment,
        ResourceKind::StatefulSet,
        ResourceKind::DaemonSet,
        ResourceKind::ReplicaSet,
        ResourceKind::Job,
        ResourceKind::CronJob,
        ResourceKind::HorizontalPodAutoscaler,
        ResourceKind::Service,
        ResourceKind::Ingress,
        ResourceKind::NetworkPolicy,
        ResourceKind::PersistentVolumeClaim,
        ResourceKind::StorageClass,
        ResourceKind::Role,
        ResourceKind::RoleBinding,
        ResourceKind::ClusterRole,
        ResourceKind::ClusterRoleBinding,
        ResourceKind::ConfigMap,
        ResourceKind::Secret,
        ResourceKind::Namespace,
        ResourceKind::Node,
        ResourceKind::Crd,
        ResourceKind::HelmRelease,
    ];
    SIDEBAR
}

pub fn kind_sidebar_index(kind: ResourceKind) -> usize {
    sidebar_kinds().iter().position(|k| *k == kind).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Navigation order must match render order, or arrow keys jump on screen
    /// (the Nodes↓→Helm(bottom)→↓→Custom(up) bug).
    #[test]
    fn sidebar_order_matches_render_order() {
        let mut rendered: Vec<ResourceKind> = Vec::new();
        for category in [
            ResourceCategory::Workloads,
            ResourceCategory::Network,
            ResourceCategory::Storage,
            ResourceCategory::Access,
            ResourceCategory::Config,
            ResourceCategory::Cluster,
            ResourceCategory::Custom,
        ] {
            rendered.extend(kinds_in_category(category));
        }
        rendered.push(ResourceKind::HelmRelease);
        let nav = sidebar_kinds();
        assert_eq!(nav.len(), rendered.len());
        for (i, k) in nav.iter().enumerate() {
            assert_eq!(*k, rendered[i], "mismatch at index {i}");
        }
    }

    #[test]
    fn kind_sidebar_indices_are_contiguous() {
        let kinds = sidebar_kinds();
        let indices: Vec<usize> = kinds.iter().map(|k| kind_sidebar_index(*k)).collect();
        let expected: Vec<usize> = (0..kinds.len()).collect();
        assert_eq!(indices, expected);
    }

    /// In `ALL`, HelmRelease(18) precedes Crd(19). In the sidebar, Crd renders above
    /// Helm, so navigation must use `sidebar_kinds` where Crd precedes HelmRelease.
    #[test]
    fn crd_precedes_helm_in_sidebar() {
        let kinds = sidebar_kinds();
        let crd = kinds.iter().position(|k| *k == ResourceKind::Crd).unwrap();
        let helm = kinds
            .iter()
            .position(|k| *k == ResourceKind::HelmRelease)
            .unwrap();
        assert!(crd < helm, "Crd must render above HelmRelease");
        assert_eq!(helm, kinds.len() - 1, "HelmRelease must be last");
    }

    #[test]
    fn renders_disconnected_screen_without_panicking() {
        use crate::app::{ConnectionState, TuiApp};
        use ratatui::{backend::TestBackend, Terminal};

        let mut app = TuiApp::new();
        app.connection = ConnectionState::Failed("boom".into());
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();

        let buffer = terminal.backend().buffer();
        let mut text = String::new();
        for y in 0..30 {
            for x in 0..100 {
                if let Some(cell) = buffer.cell((x, y)) {
                    text.push_str(cell.symbol());
                }
            }
        }
        assert!(text.contains("Failed to connect"), "screen text: {text:?}");
    }
}
