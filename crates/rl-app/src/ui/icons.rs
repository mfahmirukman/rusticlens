//! Hand-drawn 16px line icons painted with egui paths.
//!
//! No icon font is bundled, so every glyph here is a few line/arc segments on a
//! normalized 0..1 grid. Keeps the binary small and avoids missing-glyph boxes.

use std::f32::consts::{PI, TAU};

use egui::{
    pos2, vec2, Color32, CornerRadius, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui,
};

use crate::ui::theme::Theme;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Overview,
    Cluster,
    Search,
    Settings,
    Plus,
    ChevronDown,
    ChevronRight,
    Workloads,
    Config,
    Network,
    Storage,
    Access,
    Helm,
    Crds,
    Pod,
    Lock,
    Ingress,
    Namespace,
    Node,
}

impl Icon {
    /// Paint this icon inside `rect`.
    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let stroke = Stroke::new(1.5_f32, color);
        let w = rect.width();
        let h = rect.height();
        let p = |x: f32, y: f32| pos2(rect.min.x + x * w, rect.min.y + y * h);
        let seg = |a: (f32, f32), b: (f32, f32)| {
            painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
        };
        let poly = |pts: &[(f32, f32)]| {
            let points: Vec<_> = pts.iter().map(|(x, y)| p(*x, *y)).collect();
            painter.add(egui::Shape::line(points, stroke));
        };
        let circle = |cx: f32, cy: f32, r: f32| {
            painter.circle_stroke(p(cx, cy), r * w, stroke);
        };
        let dot = |cx: f32, cy: f32, r: f32| {
            painter.circle_filled(p(cx, cy), r * w, color);
        };
        let boxy = |x0: f32, y0: f32, x1: f32, y1: f32| {
            let r = Rect::from_min_max(p(x0, y0), p(x1, y1));
            painter.rect_stroke(r, CornerRadius::same(1), stroke, StrokeKind::Inside);
        };
        // Ellipse arc from `start` to `end` radians, centered at (cx, cy).
        let arc = |cx: f32, cy: f32, rx: f32, ry: f32, start: f32, end: f32| {
            let n = 16;
            let mut points = Vec::with_capacity(n + 1);
            for i in 0..=n {
                let t = i as f32 / n as f32;
                let a = start + (end - start) * t;
                points.push(pos2(
                    rect.min.x + (cx + a.cos() * rx) * w,
                    rect.min.y + (cy + a.sin() * ry) * h,
                ));
            }
            painter.add(egui::Shape::line(points, stroke));
        };

        match self {
            Icon::Overview => {
                boxy(0.10, 0.10, 0.44, 0.44);
                boxy(0.56, 0.10, 0.90, 0.44);
                boxy(0.10, 0.56, 0.44, 0.90);
                boxy(0.56, 0.56, 0.90, 0.90);
            }
            Icon::Cluster => {
                dot(0.50, 0.16, 0.09);
                dot(0.16, 0.84, 0.09);
                dot(0.84, 0.84, 0.09);
                seg((0.48, 0.24), (0.18, 0.76));
                seg((0.52, 0.24), (0.82, 0.76));
                seg((0.25, 0.84), (0.75, 0.84));
            }
            Icon::Search => {
                circle(0.42, 0.42, 0.30);
                seg((0.63, 0.63), (0.90, 0.90));
            }
            Icon::Settings => {
                circle(0.50, 0.50, 0.20);
                for i in 0..8 {
                    let a = i as f32 * PI / 4.0;
                    let (s, c) = a.sin_cos();
                    seg(
                        (0.5 + c * 0.30, 0.5 + s * 0.30),
                        (0.5 + c * 0.44, 0.5 + s * 0.44),
                    );
                }
            }
            Icon::Plus => {
                seg((0.50, 0.16), (0.50, 0.84));
                seg((0.16, 0.50), (0.84, 0.50));
            }
            Icon::ChevronDown => poly(&[(0.22, 0.38), (0.50, 0.64), (0.78, 0.38)]),
            Icon::ChevronRight => poly(&[(0.38, 0.22), (0.64, 0.50), (0.38, 0.78)]),
            Icon::Workloads => {
                boxy(0.12, 0.12, 0.60, 0.60);
                boxy(0.40, 0.40, 0.88, 0.88);
            }
            Icon::Config => {
                boxy(0.18, 0.10, 0.82, 0.90);
                seg((0.32, 0.38), (0.68, 0.38));
                seg((0.32, 0.56), (0.68, 0.56));
                seg((0.32, 0.74), (0.56, 0.74));
            }
            Icon::Network => {
                seg((0.12, 0.50), (0.88, 0.50));
                poly(&[(0.28, 0.30), (0.10, 0.50), (0.28, 0.70)]);
                poly(&[(0.72, 0.30), (0.90, 0.50), (0.72, 0.70)]);
            }
            Icon::Storage => {
                arc(0.50, 0.20, 0.34, 0.10, PI, TAU);
                seg((0.16, 0.20), (0.16, 0.78));
                seg((0.84, 0.20), (0.84, 0.78));
                arc(0.50, 0.78, 0.34, 0.10, 0.0, PI);
            }
            Icon::Access => poly(&[
                (0.50, 0.10),
                (0.86, 0.24),
                (0.86, 0.52),
                (0.50, 0.90),
                (0.14, 0.52),
                (0.14, 0.24),
                (0.50, 0.10),
            ]),
            Icon::Helm => {
                circle(0.50, 0.26, 0.13);
                seg((0.50, 0.39), (0.50, 0.86));
                seg((0.30, 0.52), (0.70, 0.52));
                poly(&[(0.20, 0.60), (0.20, 0.80), (0.36, 0.86)]);
                poly(&[(0.80, 0.60), (0.80, 0.80), (0.64, 0.86)]);
            }
            Icon::Crds => {
                boxy(0.12, 0.12, 0.88, 0.88);
                circle(0.50, 0.50, 0.14);
            }
            Icon::Pod => {
                circle(0.50, 0.50, 0.30);
                dot(0.50, 0.50, 0.10);
            }
            Icon::Lock => {
                boxy(0.24, 0.46, 0.76, 0.88);
                arc(0.50, 0.46, 0.18, 0.18, PI, TAU);
            }
            Icon::Ingress => {
                seg((0.78, 0.12), (0.78, 0.88));
                seg((0.14, 0.50), (0.66, 0.50));
                poly(&[(0.50, 0.34), (0.66, 0.50), (0.50, 0.66)]);
            }
            Icon::Namespace => {
                boxy(0.16, 0.30, 0.68, 0.84);
                boxy(0.32, 0.16, 0.84, 0.70);
            }
            Icon::Node => {
                boxy(0.20, 0.12, 0.80, 0.44);
                boxy(0.20, 0.56, 0.80, 0.88);
                dot(0.68, 0.28, 0.05);
                dot(0.68, 0.72, 0.05);
            }
        }
    }
}

/// A 28px square icon button with hover fill. Returns the click response.
pub fn button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(
            rect.shrink(1.0),
            CornerRadius::same(Theme::RADIUS_S),
            Theme::HOVER,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let color = if resp.hovered() {
        Theme::TEXT_BRIGHT
    } else {
        Theme::TEXT_MUTED
    };
    icon.paint(ui.painter(), rect.shrink(7.0), color);
    resp.on_hover_text(tooltip)
}

/// A larger 40px rail button: icon plus optional small caption beneath.
pub fn rail_button(ui: &mut Ui, icon: Icon, label: &str, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
    let fill = if active {
        Theme::SIDEBAR_ACTIVE
    } else if resp.hovered() {
        Theme::HOVER
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect.shrink(2.0), CornerRadius::same(Theme::RADIUS_M), fill);
    if active {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.left_center() + vec2(0.0, -9.0), vec2(2.5, 18.0)),
            CornerRadius::same(2),
            Theme::ACCENT,
        );
    }
    let color = if active {
        Theme::TEXT_BRIGHT
    } else if resp.hovered() {
        Theme::TEXT
    } else {
        Theme::TEXT_MUTED
    };
    let icon_center = if label.is_empty() {
        rect.center()
    } else {
        rect.center() - vec2(0.0, 4.0)
    };
    let icon_rect = Rect::from_center_size(icon_center, vec2(16.0, 16.0));
    icon.paint(ui.painter(), icon_rect, color);
    if !label.is_empty() {
        ui.painter().text(
            rect.center() + vec2(0.0, 11.0),
            egui::Align2::CENTER_CENTER,
            label,
            Theme::font_label(),
            color,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
