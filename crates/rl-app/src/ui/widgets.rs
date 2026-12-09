//! Small hand-drawn widgets shared across panels.
//!
//! These replace stock egui chrome (buttons, collapsing headers, badges) so the
//! whole app reads as one theme instead of default-widget mixed with custom fills.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, Ui};

use crate::ui::icons::Icon;
use crate::ui::theme::Theme;

/// Underline tab. Returns true when clicked.
pub fn tab(ui: &mut Ui, selected: bool, label: &str) -> bool {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), Theme::font_body(), Theme::TEXT_MUTED);
    let pad = vec2(12.0, 6.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::click());
    let color = if selected {
        Theme::TEXT_BRIGHT
    } else if resp.hovered() {
        Theme::TEXT
    } else {
        Theme::TEXT_MUTED
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        Theme::font_body(),
        color,
    );
    let underline = if selected {
        Some(Stroke::new(2.0_f32, Theme::ACCENT))
    } else if resp.hovered() {
        Some(Stroke::new(1.0_f32, Theme::BORDER_STRONG))
    } else {
        None
    };
    if let Some(s) = underline {
        ui.painter()
            .hline(rect.left()..=rect.right(), rect.bottom() - 1.0, s);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Rounded translucent badge.
pub fn chip(ui: &mut Ui, text: &str, color: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(11.0), color);
    let pad = vec2(8.0, 2.0);
    let (rect, _) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(9),
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36),
    );
    ui.painter().galley(rect.min + pad, galley, color);
}

/// Colored status dot plus label.
pub fn status(ui: &mut Ui, label: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(9.0, 14.0), Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 3.5, Theme::status_color(label));
        ui.label(egui::RichText::new(label).size(12.0).color(Theme::TEXT));
    });
}

/// Collapsible group header with chevron and icon. Returns true when toggled.
pub fn group_header(ui: &mut Ui, icon: Icon, label: &str, open: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            rect.shrink2(vec2(2.0, 1.0)),
            CornerRadius::same(Theme::RADIUS_S),
            Theme::HOVER,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let chevron = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let chev = Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), vec2(12.0, 12.0));
    chevron.paint(ui.painter(), chev, Theme::TEXT_MUTED);
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 31.0, rect.center().y), vec2(14.0, 14.0));
    icon.paint(ui.painter(), icon_rect, Theme::TEXT_MUTED);
    ui.painter().text(
        pos2(rect.left() + 44.0, rect.center().y),
        Align2::LEFT_CENTER,
        label.to_uppercase(),
        Theme::font_label(),
        Theme::TEXT_MUTED,
    );
    resp.clicked()
}

/// Case-insensitive substring match used by [`searchable_combo`].
fn option_matches(option: &str, query: &str) -> bool {
    let needle = query.trim().to_lowercase();
    needle.is_empty() || option.to_lowercase().contains(&needle)
}

/// Combo box with a search field in the popup. Returns the picked option.
pub fn searchable_combo(
    ui: &mut Ui,
    id_salt: &str,
    selected: &str,
    options: &[String],
    width: f32,
) -> Option<String> {
    let search_id = egui::Id::new(("searchable_combo", id_salt));
    let mut query = ui
        .data(|d| d.get_temp::<String>(search_id))
        .unwrap_or_default();

    let mut picked = None;
    let popped = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(egui::RichText::new(selected).size(12.0))
        .width(width)
        // The default CloseOnClick shuts the popup on the first click into the
        // search field. Keep it open for inside clicks and close on pick.
        .close_behavior(egui::containers::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let search = ui.add(
                egui::TextEdit::singleline(&mut query)
                    .hint_text("Search...")
                    .desired_width(width - 8.0),
            );
            // The popup body only runs while open; keep the field focused so
            // typing works without a second click.
            if !search.has_focus() {
                search.request_focus();
            }
            let needle = query.clone();
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for option in options {
                        if option_matches(option, &needle)
                            && ui.selectable_label(option == selected, option).clicked()
                        {
                            picked = Some(option.clone());
                        }
                    }
                });
        });

    // `ComboBox::is_open` needs the combo's internal button id; the returned
    // inner is the authoritative "popup ran this frame" signal.
    if popped.inner.is_none() {
        // Closed: next open starts from a clean search. Only drop the query on
        // the closing frame so typing inside the popup is never erased.
        let had = ui
            .data(|d| d.get_temp::<bool>(search_id.with("open")))
            .unwrap_or(false);
        if had {
            query.clear();
        }
        ui.data_mut(|d| d.insert_temp(search_id.with("open"), false));
    } else {
        ui.data_mut(|d| d.insert_temp(search_id.with("open"), true));
    }
    if picked.is_some() {
        ui.memory_mut(|mem| mem.close_popup());
    }
    ui.data_mut(|d| d.insert_temp(search_id, query));
    picked
}

/// Full-width navigation row with hover fill and accent bar when selected.
pub fn nav_row(ui: &mut Ui, label: &str, selected: bool, indent: bool) -> Response {
    nav_row_impl(ui, None, label, selected, indent)
}

/// Like [`nav_row`] but with a leading resource icon.
pub fn nav_row_icon(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    indent: bool,
) -> Response {
    nav_row_impl(ui, Some(icon), label, selected, indent)
}

fn nav_row_impl(
    ui: &mut Ui,
    icon: Option<Icon>,
    label: &str,
    selected: bool,
    indent: bool,
) -> Response {
    let height = 26.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if selected {
        ui.painter().rect_filled(
            rect.shrink2(vec2(2.0, 1.0)),
            CornerRadius::same(Theme::RADIUS_S),
            Theme::SIDEBAR_ACTIVE,
        );
        ui.painter().rect_filled(
            Rect::from_min_size(rect.left_top() + vec2(2.0, 4.0), vec2(2.5, height - 8.0)),
            CornerRadius::same(2),
            Theme::ACCENT,
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(
            rect.shrink2(vec2(2.0, 1.0)),
            CornerRadius::same(Theme::RADIUS_S),
            Theme::HOVER,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let color = if selected {
        Theme::TEXT_BRIGHT
    } else if resp.hovered() {
        Theme::TEXT
    } else {
        Theme::TEXT_MUTED
    };
    let left = rect.left() + if indent { 12.0 } else { 8.0 };
    let text_x = if let Some(icon) = icon {
        icon.paint(
            ui.painter(),
            Rect::from_center_size(pos2(left + 8.0, rect.center().y), vec2(14.0, 14.0)),
            color,
        );
        left + 22.0
    } else {
        left + if indent { 10.0 } else { 4.0 }
    };
    ui.painter().text(
        pos2(text_x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        Theme::font_row(),
        color,
    );
    resp
}

/// Centered empty state with an icon, title and a hint line.
pub fn empty_state(ui: &mut Ui, icon: Icon, title: &str, hint: &str) {
    ui.add_space(32.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
        icon.paint(ui.painter(), rect, Theme::BORDER_STRONG);
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(title)
                .size(14.0)
                .strong()
                .color(Theme::TEXT),
        );
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(hint)
                .size(11.5)
                .color(Theme::TEXT_MUTED),
        );
    });
}

/// Reserve the response of a labelled section title (small uppercase).
pub fn section_label(ui: &mut Ui, text: &str) -> Response {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .size(10.0)
            .strong()
            .color(Theme::TEXT_MUTED),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_matches_is_case_insensitive_and_empty_matches_all() {
        assert!(option_matches("default", ""));
        assert!(option_matches("default", "DEF"));
        assert!(option_matches("99coid-router-develop", "  Router  "));
        assert!(!option_matches("default", "prod"));
    }
}

#[cfg(test)]
mod combo_typing_tests {
    use super::*;

    fn text_event(text: &str) -> egui::Event {
        egui::Event::Text(text.to_owned())
    }

    fn click(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            },
        ]
    }

    fn frame(ctx: &egui::Context, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 400.0),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add_space(8.0);
                let options = vec!["default".to_string(), "dev".to_string()];
                let _ = searchable_combo(ui, "ns_test", "default", &options, 170.0);
            });
        });
    }

    #[test]
    fn typing_in_search_accumulates() {
        let ctx = egui::Context::default();
        Theme::apply(&ctx);
        frame(&ctx, vec![]);
        frame(&ctx, click(egui::pos2(40.0, 20.0)));
        frame(&ctx, Vec::new());
        frame(&ctx, vec![text_event("d")]);
        frame(&ctx, vec![text_event("e")]);
        frame(&ctx, vec![text_event("v")]);
        let query =
            ctx.data(|d| d.get_temp::<String>(egui::Id::new(("searchable_combo", "ns_test"))));
        assert_eq!(query.as_deref(), Some("dev"), "query got erased");
    }
}
