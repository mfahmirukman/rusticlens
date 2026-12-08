use super::prelude::*;
use super::*;

pub(super) fn draw_overview(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let c = colors(app);
    let mut lines = vec![
        Line::from(Span::styled(
            "Cluster Overview",
            Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    if !app.active_context.is_empty() {
        lines.push(Line::from(format!("Context: {}", app.active_context)));
        lines.push(Line::from(format!("Namespace: {}", app.active_namespace)));
        lines.push(Line::from(""));
    }
    match &app.dashboard {
        Some(d) => {
            lines.push(Line::from(format!(
                "Pods: total={} running={} pending={} failed={} succeeded={} unknown={}",
                d.total_pods,
                d.running_pods,
                d.pending_pods,
                d.failed_pods,
                d.succeeded_pods,
                d.unknown_pods
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Nodes",
                Style::default().fg(c.accent).add_modifier(Modifier::BOLD),
            )));
            for node in &d.nodes {
                lines.push(Line::from(format!(
                    "  {} ready={} pods={} cpu={} mem={}",
                    node.name, node.ready, node.pods, node.cpu_allocatable, node.memory_allocatable
                )));
            }
        }
        None => lines.push(Line::from(Span::styled(
            "Loading dashboard… (press r to refresh)",
            Style::default().fg(c.muted),
        ))),
    }
    let widget = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Overview ")
            .border_style(Style::default().fg(c.accent)),
    );
    frame.render_widget(widget, area);
}
