use egui::{vec2, Align2, CornerRadius, Rect, ScrollArea, Sense, Ui};

use crate::ui::icons::{self, Icon};
use crate::ui::theme::Theme;

const RAIL_WIDTH: f32 = 56.0;

#[derive(Debug, Default)]
pub struct IconRailState {
    pub context_menu_open: bool,
    pub context_search: String,
}

#[derive(Debug, Default)]
pub struct IconRailAction {
    pub switch_to: Option<String>,
    pub show_overview: bool,
    pub pin: Option<String>,
    pub unpin: Option<String>,
    pub open_settings: bool,
}

pub fn rail_width() -> f32 {
    RAIL_WIDTH
}

pub fn show(
    ui: &mut Ui,
    state: &mut IconRailState,
    pinned_contexts: &[String],
    active_context: &str,
) -> IconRailAction {
    let mut action = IconRailAction::default();

    ui.add_space(10.0);
    ui.vertical_centered(|ui| {
        if icons::rail_button(ui, Icon::Overview, "", false).clicked() {
            action.show_overview = true;
        }
        ui.add_space(2.0);
        if icons::rail_button(ui, Icon::Cluster, "", false).clicked() {
            state.context_menu_open = !state.context_menu_open;
        }
    });

    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.center().y,
        egui::Stroke::new(1.0_f32, Theme::BORDER),
    );
    ui.add_space(8.0);

    ScrollArea::vertical()
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                for ctx in pinned_contexts {
                    show_pinned_tile(ui, ctx, active_context, &mut action);
                    ui.add_space(4.0);
                }
            });
        });

    ui.add_space(4.0);
    ui.vertical_centered(|ui| {
        if icons::rail_button(ui, Icon::Plus, "", false).clicked() {
            state.context_menu_open = true;
        }
        ui.add_space(2.0);
        if icons::rail_button(ui, Icon::Settings, "", false).clicked() {
            action.open_settings = true;
        }
    });
    ui.add_space(8.0);

    action
}

pub fn show_context_menu(
    ctx: &egui::Context,
    state: &mut IconRailState,
    all_contexts: &[String],
    pinned_contexts: &[String],
    active_context: &str,
) -> IconRailAction {
    let mut action = IconRailAction::default();
    if !state.context_menu_open {
        return action;
    }

    let mut open = true;
    egui::Window::new("All clusters")
        .open(&mut open)
        .collapsible(false)
        .default_width(360.0)
        .default_pos(egui::pos2(64.0, 48.0))
        .show(ctx, |ui| {
            ui.label(
                egui::RichText::new("Contexts from your kubeconfig")
                    .small()
                    .color(Theme::TEXT_MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.context_search)
                    .hint_text("Search contexts...")
                    .desired_width(f32::INFINITY),
            );
            ui.separator();

            let query = state.context_search.to_lowercase();
            ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(320.0)
                .show(ui, |ui| {
                    for context in all_contexts {
                        if !query.is_empty() && !context.to_lowercase().contains(&query) {
                            continue;
                        }
                        show_catalog_row(
                            ui,
                            context,
                            active_context,
                            pinned_contexts.contains(&context.to_string()),
                            &mut action,
                        );
                    }
                });
            ui.add_space(4.0);
            if crate::ui::settings_dialog::settings_link(ui) {
                action.open_settings = true;
                state.context_menu_open = false;
            }
        });

    if !open {
        state.context_menu_open = false;
    }

    action
}

fn show_pinned_tile(ui: &mut Ui, context: &str, active_context: &str, action: &mut IconRailAction) {
    let active = context == active_context;
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 40.0), Sense::click());
    let fill = if active {
        Theme::ACCENT_ACTIVE_BG
    } else if resp.hovered() {
        Theme::HOVER
    } else {
        Theme::SIDEBAR_ACTIVE
    };
    ui.painter()
        .rect_filled(rect.shrink(1.0), CornerRadius::same(Theme::RADIUS_M), fill);
    if active {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            CornerRadius::same(Theme::RADIUS_M),
            egui::Stroke::new(1.0_f32, Theme::ACCENT),
            egui::StrokeKind::Inside,
        );
        ui.painter().rect_filled(
            Rect::from_min_size(rect.left_center() + vec2(0.0, -9.0), vec2(2.5, 18.0)),
            CornerRadius::same(2),
            Theme::ACCENT,
        );
    }
    let color = if active {
        Theme::TEXT_BRIGHT
    } else {
        Theme::TEXT_MUTED
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        context_initials(context),
        Theme::font_body(),
        color,
    );

    if resp.clicked() && !active {
        action.switch_to = Some(context.to_string());
    }
    let resp = resp.on_hover_text(if active {
        format!("{context}\n(current)")
    } else {
        format!("{context}\nClick to switch")
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.context_menu(|ui| {
        if ui.button("Unpin from rail").clicked() {
            action.unpin = Some(context.to_string());
            ui.close_menu();
        }
    });
}

fn context_initials(context: &str) -> String {
    let short = context
        .rsplit_once('/')
        .map(|(_, tail)| tail)
        .unwrap_or(context);
    let mut out = String::new();
    for part in short.split(['-', '_', '.', ':']) {
        if let Some(c) = part.chars().next() {
            out.extend(c.to_uppercase());
        }
        if out.chars().count() >= 2 {
            break;
        }
    }
    if out.is_empty() {
        out.push_str(&short.chars().take(1).collect::<String>().to_uppercase());
    }
    out
}

fn show_catalog_row(
    ui: &mut Ui,
    context: &str,
    active_context: &str,
    pinned: bool,
    action: &mut IconRailAction,
) {
    let active = context == active_context;
    ui.horizontal(|ui| {
        let label = if active {
            egui::RichText::new(context).color(Theme::ACCENT)
        } else {
            egui::RichText::new(context).color(Theme::TEXT)
        };
        let row = ui.selectable_label(active, label);
        if (row.clicked() || row.double_clicked()) && !active {
            action.switch_to = Some(context.to_string());
            action.show_overview = false;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if pinned {
                if ui.small_button("Unpin").clicked() {
                    action.unpin = Some(context.to_string());
                }
            } else if ui.small_button("Pin").clicked() {
                action.pin = Some(context.to_string());
            }
            if active {
                ui.label(egui::RichText::new("active").small().color(Theme::SUCCESS));
            }
        });
    });
}

/// Build 1–3 short lines for a narrow label. Kept for callers/tests that need a
/// wrapped context name rather than the 2-letter initials tile.
#[allow(dead_code)]
pub fn context_label_lines(name: &str) -> Vec<String> {
    const MAX_LINE: usize = 13;
    const MAX_LINES: usize = 3;

    let short = name
        .rsplit_once('/')
        .map(|(_, tail)| tail)
        .or_else(|| name.rsplit_once(':').map(|(_, tail)| tail))
        .unwrap_or(name);

    if short.len() <= MAX_LINE {
        return vec![short.to_string()];
    }

    let parts: Vec<&str> = short.split('-').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        let tail = parts[parts.len().saturating_sub(3)..].join("-");
        if tail.len() <= MAX_LINE * MAX_LINES {
            return wrap_lines(&tail, MAX_LINE, MAX_LINES);
        }
    }

    wrap_lines(short, MAX_LINE, MAX_LINES)
}

fn wrap_lines(text: &str, max_line: usize, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = text;
    while lines.len() < max_lines && !rest.is_empty() {
        if rest.len() <= max_line {
            lines.push(rest.to_string());
            break;
        }
        let mut split_at = max_line;
        while split_at > 0 && !rest.is_char_boundary(split_at) {
            split_at -= 1;
        }
        if split_at == 0 {
            break;
        }
        lines.push(rest[..split_at].to_string());
        rest = rest[split_at..].trim_start_matches('-');
    }
    if lines.len() == max_lines && !rest.is_empty() {
        if let Some(last) = lines.last_mut() {
            if last.len() < max_line {
                last.push_str("...");
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_context_is_one_line() {
        assert_eq!(context_label_lines("dev"), vec!["dev"]);
    }

    #[test]
    fn long_context_uses_tail_segments() {
        let lines = context_label_lines("teleport-v2.example.net-tke-rumah123-dev");
        assert!(!lines.is_empty());
        assert!(lines.join("-").contains("rumah123"));
    }

    #[test]
    fn initials_take_two_segments() {
        assert_eq!(context_initials("prod-cluster"), "PC");
        assert_eq!(context_initials("a/b/dev"), "D");
    }
}
