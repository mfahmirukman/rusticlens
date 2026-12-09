use egui::{Align, Label, RichText, ScrollArea, TextEdit, Ui};

use crate::ui::theme::Theme;
use crate::ui::widgets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    Describe,
    Events,
    Metrics,
}

pub struct DetailState {
    pub tab: DetailTab,
    pub yaml: String,
    pub events: String,
    pub metrics: String,
    pub resource_name: String,
    /// Rolling namespace totals sampled from the Metrics tab (millicores).
    pub metrics_cpu: Vec<f32>,
    /// Rolling namespace totals sampled from the Metrics tab (MiB).
    pub metrics_mem: Vec<f32>,
}

#[derive(Debug, Default)]
pub struct DetailSearchState {
    pub query: String,
    pub match_index: usize,
    pub focus_field: bool,
}

impl DetailState {
    pub fn clear(&mut self) {
        self.yaml.clear();
        self.events.clear();
        self.metrics.clear();
        self.resource_name.clear();
        self.metrics_cpu.clear();
        self.metrics_mem.clear();
    }

    fn active_text(&self) -> &str {
        match self.tab {
            DetailTab::Describe => &self.yaml,
            DetailTab::Events => &self.events,
            DetailTab::Metrics => &self.metrics,
        }
    }

    fn supports_search(&self) -> bool {
        matches!(self.tab, DetailTab::Describe | DetailTab::Events)
    }
}

/// Append namespace CPU/memory totals parsed from the Metrics text.
pub fn record_metrics_sample(state: &mut DetailState, text: &str) {
    let mut cpu = 0.0f64;
    let mut mem = 0.0f64;
    let mut seen = false;
    for line in text.lines() {
        if let Some((_, rest)) = line.split_once("CPU: ") {
            if let Some(value) = rest.split_whitespace().next() {
                if let Some(v) = parse_cpu_millis(value) {
                    cpu += v;
                    seen = true;
                }
            }
        }
        if let Some((_, rest)) = line.split_once("MEM: ") {
            if let Some(value) = rest.split_whitespace().next() {
                if let Some(v) = parse_mem_mib(value) {
                    mem += v;
                    seen = true;
                }
            }
        }
    }
    if !seen {
        return;
    }
    const MAX_SAMPLES: usize = 120;
    state.metrics_cpu.push(cpu as f32);
    state.metrics_mem.push(mem as f32);
    if state.metrics_cpu.len() > MAX_SAMPLES {
        state.metrics_cpu.remove(0);
    }
    if state.metrics_mem.len() > MAX_SAMPLES {
        state.metrics_mem.remove(0);
    }
}

fn parse_cpu_millis(text: &str) -> Option<f64> {
    let text = text.trim();
    let (value, scale) = match text.chars().last()? {
        'n' => (&text[..text.len() - 1], 1e-6),
        'u' => (&text[..text.len() - 1], 1e-3),
        'm' => (&text[..text.len() - 1], 1.0),
        _ => (text, 1000.0),
    };
    value.parse::<f64>().ok().map(|v| v * scale)
}

fn parse_mem_mib(text: &str) -> Option<f64> {
    let text = text.trim();
    let units = [
        ("Ti", 1024.0 * 1024.0),
        ("Gi", 1024.0),
        ("Mi", 1.0),
        ("Ki", 1.0 / 1024.0),
        ("T", 1.0e6),
        ("G", 1.0e3),
        ("M", 1.0),
        ("K", 1.0e-3),
    ];
    for (suffix, scale) in units {
        if let Some(value) = text.strip_suffix(suffix) {
            return value.parse::<f64>().ok().map(|v| v * scale);
        }
    }
    text.parse::<f64>()
        .ok()
        .map(|bytes| bytes / (1024.0 * 1024.0))
}

fn metrics_charts(ui: &mut egui::Ui, state: &DetailState) {
    if state.metrics_cpu.is_empty() && state.metrics_mem.is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        let cpu_now = state.metrics_cpu.last().copied().unwrap_or(0.0);
        let mem_now = state.metrics_mem.last().copied().unwrap_or(0.0);
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(format!("CPU {cpu_now:.0}m"))
                    .small()
                    .color(Theme::TEXT_MUTED),
            );
            sparkline(ui, &state.metrics_cpu, Theme::ACCENT, 34.0);
        });
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(format!("Memory {mem_now:.0} MiB"))
                    .small()
                    .color(Theme::TEXT_MUTED),
            );
            sparkline(ui, &state.metrics_mem, Theme::LINK, 34.0);
        });
    });
    ui.add_space(4.0);
}

fn sparkline(ui: &mut egui::Ui, values: &[f32], color: egui::Color32, height: f32) {
    let width = ui.available_width().clamp(80.0, 260.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, Theme::LOG_BG);
    if values.is_empty() {
        return;
    }
    let max = values.iter().copied().fold(0.0f32, f32::max).max(1.0);
    let last = values.len().saturating_sub(1).max(1) as f32;
    let points: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let x = egui::lerp(rect.left()..=rect.right(), i as f32 / last);
            let y = egui::lerp(
                rect.bottom()..=rect.top() + 2.0,
                (value / max).clamp(0.0, 1.0) * 0.9,
            );
            egui::pos2(x, y)
        })
        .collect();
    if points.len() == 1 {
        painter.circle_filled(points[0], 2.0, color);
    } else {
        painter.add(egui::Shape::line(points, egui::Stroke::new(1.5_f32, color)));
    }
}

impl DetailSearchState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn open(&mut self) {
        self.focus_field = true;
    }
}

/// Header for the detail side panel. Returns `true` when the user closes the panel.
pub fn show_header(
    ui: &mut Ui,
    active: &mut DetailTab,
    resource_name: &str,
    search: &mut DetailSearchState,
) -> bool {
    let mut close = false;
    ui.horizontal(|ui| {
        if !resource_name.is_empty() {
            egui::Frame::new()
                .fill(Theme::ACCENT_ACTIVE_BG)
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(resource_name)
                            .size(12.0)
                            .strong()
                            .color(Theme::ACCENT),
                    );
                });
            ui.add_space(4.0);
        }
        tab_btn(ui, active, DetailTab::Describe, "Describe");
        tab_btn(ui, active, DetailTab::Events, "Events");
        tab_btn(ui, active, DetailTab::Metrics, "Metrics");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("X").color(Theme::TEXT_MUTED))
                        .frame(false),
                )
                .on_hover_text("Close")
                .clicked()
            {
                close = true;
            }
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("Find").color(Theme::TEXT_MUTED))
                        .frame(false),
                )
                .on_hover_text("Search (Ctrl+F)")
                .clicked()
            {
                search.open();
            }
        });
    });
    ui.add_space(4.0);
    ui.separator();
    close
}

pub fn show_content(ui: &mut Ui, state: &mut DetailState, search: &mut DetailSearchState) {
    let area_height = ui.available_height().max(0.0);
    ui.allocate_ui(egui::vec2(ui.available_width(), area_height), |ui| {
        ui.set_min_height(area_height);
        ui.set_max_height(area_height);

        let text = state.active_text();
        let empty_hint = match state.tab {
            DetailTab::Describe => "Select a resource to view YAML.",
            DetailTab::Events => "Select a resource to view events.",
            DetailTab::Metrics => {
                "Pod metrics (requires metrics-server). Select pods and open Metrics."
            }
        };

        if text.is_empty() {
            ui.label(egui::RichText::new(empty_hint).color(Theme::TEXT_MUTED));
            return;
        }

        if state.tab == DetailTab::Metrics {
            metrics_charts(ui, state);
        }

        let mut scroll_to_match = false;
        if state.supports_search() {
            scroll_to_match = show_search_bar(ui, text, search);
        }

        let scroll_height = ui.available_height().max(0.0);
        let matches = find_matches(text, &search.query);
        if search.match_index >= matches.len() && !matches.is_empty() {
            search.match_index = matches.len() - 1;
        }
        let current_match = matches.get(search.match_index).copied();

        ScrollArea::both()
            .auto_shrink([false, false])
            .max_height(scroll_height)
            .show(ui, |ui| {
                if search.query.is_empty() || !state.supports_search() {
                    selectable_text(ui, text, state.tab == DetailTab::Describe);
                    return;
                }

                let mut scroll_target = None;
                for (line_start, line) in iter_lines(text) {
                    let line_end = line_start + line.len();
                    let line_has_match = current_match
                        .is_some_and(|m| m >= line_start && m < line_end.saturating_add(1));
                    let response = ui.horizontal_wrapped(|ui| {
                        render_line_with_highlights(
                            ui,
                            line,
                            line_start,
                            &search.query,
                            current_match,
                        );
                    });
                    if line_has_match {
                        scroll_target = Some(response.response.rect);
                    }
                }
                if scroll_to_match {
                    if let Some(rect) = scroll_target {
                        ui.scroll_to_rect(rect, Some(Align::TOP));
                    }
                }
            });
    });
}

fn show_search_bar(ui: &mut Ui, text: &str, search: &mut DetailSearchState) -> bool {
    let matches = find_matches(text, &search.query);
    let mut scroll_to_match = false;
    let search_id = egui::Id::new("detail_panel_search");

    ui.horizontal(|ui| {
        let response = ui.add(
            TextEdit::singleline(&mut search.query)
                .id(search_id)
                .hint_text("Search...")
                .desired_width(ui.available_width().min(180.0)),
        );
        if search.focus_field {
            response.request_focus();
            search.focus_field = false;
        }
        if response.changed() {
            search.match_index = 0;
            scroll_to_match = true;
        }

        if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if ui.input(|i| i.modifiers.shift) {
                prev_match(search, matches.len());
            } else {
                next_match(search, matches.len());
            }
            scroll_to_match = true;
        }

        if matches.is_empty() {
            if !search.query.is_empty() {
                ui.label(egui::RichText::new("No matches").color(Theme::TEXT_MUTED));
            }
        } else {
            ui.label(
                egui::RichText::new(format!("{} / {}", search.match_index + 1, matches.len()))
                    .color(Theme::TEXT_MUTED),
            );
            if ui
                .small_button("^")
                .on_hover_text("Previous (Shift+Enter)")
                .clicked()
            {
                prev_match(search, matches.len());
                scroll_to_match = true;
            }
            if ui.small_button("v").on_hover_text("Next (Enter)").clicked() {
                next_match(search, matches.len());
                scroll_to_match = true;
            }
        }

        if ui
            .small_button("Clr")
            .on_hover_text("Clear search")
            .clicked()
        {
            search.query.clear();
            search.match_index = 0;
        }
    });
    ui.add_space(4.0);
    scroll_to_match
}

fn next_match(search: &mut DetailSearchState, count: usize) {
    if count == 0 {
        search.match_index = 0;
        return;
    }
    search.match_index = (search.match_index + 1) % count;
}

fn prev_match(search: &mut DetailSearchState, count: usize) {
    if count == 0 {
        search.match_index = 0;
        return;
    }
    search.match_index = if search.match_index == 0 {
        count - 1
    } else {
        search.match_index - 1
    };
}

fn find_matches(text: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let haystack = text.to_lowercase();
    let needle = query.to_lowercase();
    let mut matches = Vec::new();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(&needle) {
        matches.push(start + rel);
        start += rel + needle.len().max(1);
    }
    matches
}

fn iter_lines(text: &str) -> impl Iterator<Item = (usize, &str)> + '_ {
    let mut offset = 0;
    text.split('\n').map(move |line| {
        let start = offset;
        offset += line.len() + 1;
        (start, line)
    })
}

fn render_line_with_highlights(
    ui: &mut Ui,
    line: &str,
    line_start: usize,
    query: &str,
    current_match: Option<usize>,
) {
    let lower_line = line.to_lowercase();
    let lower_query = query.to_lowercase();
    let mut byte = 0;
    while byte < line.len() {
        if let Some(rel) = lower_line[byte..].find(&lower_query) {
            if rel > 0 {
                ui.add(
                    Label::new(RichText::new(&line[byte..byte + rel]).monospace()).selectable(true),
                );
            }
            let match_start = byte + rel;
            let match_end = match_start + lower_query.len();
            let global = line_start + match_start;
            let is_current = current_match == Some(global);
            let bg = if is_current {
                Theme::SEARCH_CURRENT
            } else {
                Theme::SEARCH_HIGHLIGHT
            };
            ui.add(
                Label::new(
                    RichText::new(&line[match_start..match_end])
                        .monospace()
                        .background_color(bg),
                )
                .selectable(true),
            );
            byte = match_end;
        } else {
            ui.add(Label::new(RichText::new(&line[byte..]).monospace()).selectable(true));
            break;
        }
    }
    if line.is_empty() {
        ui.add_space(ui.text_style_height(&egui::TextStyle::Monospace));
    }
}

/// Read-only multiline text that supports click-drag selection and Ctrl+C copy.
/// Read-only text with optional YAML key/comment tinting. Selection and copy
/// still work; writes go to a throwaway buffer so the view stays read-only.
fn selectable_text(ui: &mut Ui, text: &str, tint_yaml: bool) {
    let mut buffer = text;
    let mut layouter = |ui: &Ui, layout_text: &str, wrap_width: f32| {
        let mut job = if tint_yaml {
            yaml_layout_job(layout_text)
        } else {
            plain_layout_job(layout_text)
        };
        job.wrap.max_width = wrap_width;
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    ui.add(
        TextEdit::multiline(&mut buffer)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY)
            .interactive(true)
            .frame(false)
            .layouter(&mut layouter),
    );
}

fn text_format(color: egui::Color32) -> egui::TextFormat {
    egui::TextFormat {
        font_id: egui::FontId::monospace(12.5),
        color,
        ..Default::default()
    }
}

fn plain_layout_job(text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, text_format(Theme::TEXT));
    job
}

/// Colour YAML keys and comments. Cheap line scan, good enough for a detail
/// pane; no full YAML parse.
fn yaml_layout_job(text: &str) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for raw in text.split_inclusive('\n') {
        let (body, newline) = match raw.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (raw, ""),
        };
        let trimmed = body.trim_start();
        if trimmed.starts_with('#') {
            job.append(raw, 0.0, text_format(Theme::TEXT_MUTED));
            continue;
        }
        match body.split_once(':') {
            Some((key, value))
                if !key.ends_with("http") && !key.ends_with("https") && !key.ends_with('"') =>
            {
                job.append(key, 0.0, text_format(Theme::ACCENT));
                job.append(":", 0.0, text_format(Theme::TEXT_MUTED));
                job.append(&format!("{value}{newline}"), 0.0, text_format(Theme::TEXT));
            }
            _ => job.append(raw, 0.0, text_format(Theme::TEXT)),
        }
    }
    job
}

fn tab_btn(ui: &mut Ui, active: &mut DetailTab, tab: DetailTab, label: &str) {
    if widgets::tab(ui, *active == tab, label) {
        *active = tab;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> DetailState {
        DetailState {
            tab: DetailTab::Metrics,
            yaml: String::new(),
            events: String::new(),
            metrics: String::new(),
            resource_name: String::new(),
            metrics_cpu: Vec::new(),
            metrics_mem: Vec::new(),
        }
    }

    #[test]
    fn parses_cpu_quantities_to_millicores() {
        assert_eq!(parse_cpu_millis("150m"), Some(150.0));
        assert_eq!(parse_cpu_millis("1"), Some(1000.0));
        assert_eq!(parse_cpu_millis("2500u"), Some(2.5));
        assert_eq!(parse_cpu_millis("bogus"), None);
    }

    #[test]
    fn parses_memory_quantities_to_mib() {
        assert_eq!(parse_mem_mib("128Mi"), Some(128.0));
        assert_eq!(parse_mem_mib("1Gi"), Some(1024.0));
        assert_eq!(parse_mem_mib("1048576"), Some(1.0));
        assert_eq!(parse_mem_mib("nope"), None);
    }

    #[test]
    fn record_sums_all_pod_lines() {
        let mut detail = state();
        let text = "pod-a  CPU: 100m  MEM: 64Mi\npod-b  CPU: 50m  MEM: 32Mi\n";
        record_metrics_sample(&mut detail, text);
        assert_eq!(detail.metrics_cpu, vec![150.0]);
        assert_eq!(detail.metrics_mem, vec![96.0]);
    }

    #[test]
    fn record_ignores_text_without_metrics() {
        let mut detail = state();
        record_metrics_sample(&mut detail, "No metrics available");
        assert!(detail.metrics_cpu.is_empty());
    }

    #[test]
    fn history_is_bounded() {
        let mut detail = state();
        for _ in 0..200 {
            record_metrics_sample(&mut detail, "pod  CPU: 1m  MEM: 1Mi");
        }
        assert_eq!(detail.metrics_cpu.len(), 120);
    }
}
