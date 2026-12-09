use egui::{Color32, Context, Stroke, Visuals};

use rl_core::load_settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn from_settings() -> Self {
        match load_settings().theme.as_deref() {
            Some("light") => Self::Light,
            _ => Self::Dark,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

pub struct Theme;

impl Theme {
    // Palette mirrors the Lens/Freelens dark theme tokens so the app reads as a
    // Lens-family IDE: dark canvas, lighter sidebar, teal brand accent.
    pub const BG: Color32 = Color32::from_rgb(0x1e, 0x21, 0x24);
    pub const PANEL: Color32 = Color32::from_rgb(0x26, 0x2b, 0x2f);
    pub const PANEL_ELEVATED: Color32 = Color32::from_rgb(0x2e, 0x31, 0x36);
    pub const SIDEBAR: Color32 = Color32::from_rgb(0x36, 0x39, 0x3e);
    pub const SIDEBAR_LOGO: Color32 = Color32::from_rgb(0x41, 0x44, 0x48);
    pub const SIDEBAR_ACTIVE: Color32 = Color32::from_rgb(0x2b, 0x2f, 0x34);
    pub const HOTBAR: Color32 = Color32::from_rgb(0x25, 0x27, 0x29);
    pub const BORDER: Color32 = Color32::from_rgb(0x37, 0x3a, 0x3e);
    pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x4c, 0x50, 0x53);
    pub const TEXT: Color32 = Color32::from_rgb(0xdc, 0xdd, 0xe0);
    pub const TEXT_BRIGHT: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8e, 0x92, 0x97);
    pub const ACCENT: Color32 = Color32::from_rgb(0x00, 0xa7, 0xa0);
    pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x00, 0x84, 0x7e);
    pub const LINK: Color32 = Color32::from_rgb(0x3d, 0x90, 0xce);
    pub const SUCCESS: Color32 = Color32::from_rgb(0x4c, 0xaf, 0x50);
    pub const WARNING: Color32 = Color32::from_rgb(0xff, 0x98, 0x00);
    pub const ERROR: Color32 = Color32::from_rgb(0xce, 0x39, 0x33);
    pub const HOVER: Color32 = Color32::from_rgb(0x30, 0x34, 0x39);
    pub const ROW_STRIPE: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x33);
    pub const ROW_SELECTED: Color32 = Color32::from_rgb(0x38, 0x3c, 0x42);
    pub const ACCENT_ACTIVE_BG: Color32 = Color32::from_rgb(0x1f, 0x3a, 0x3a);
    pub const INPUT_BG: Color32 = Color32::from_rgb(0x1e, 0x21, 0x25);
    pub const LOG_BG: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
    pub const SEARCH_HIGHLIGHT: Color32 = Color32::from_rgb(0x50, 0x46, 0x14);
    pub const SEARCH_CURRENT: Color32 = Color32::from_rgb(0x78, 0x5a, 0x14);

    pub const LIGHT_BG: Color32 = Color32::from_rgb(0xf1, 0xf1, 0xf1);
    pub const LIGHT_PANEL: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
    pub const LIGHT_PANEL_ELEVATED: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
    #[allow(dead_code)]
    pub const LIGHT_SIDEBAR: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xe8);
    pub const LIGHT_BORDER: Color32 = Color32::from_rgb(0xc9, 0xcf, 0xd3);
    pub const LIGHT_TEXT: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
    #[allow(dead_code)]
    pub const LIGHT_TEXT_MUTED: Color32 = Color32::from_rgb(0x55, 0x57, 0x5d);
    pub const LIGHT_ROW_SELECTED: Color32 = Color32::from_rgb(0xe4, 0xea, 0xec);
    pub const LIGHT_LOG_BG: Color32 = Color32::from_rgb(0xfa, 0xfc, 0xff);

    pub const RADIUS_S: u8 = 4;
    pub const RADIUS_M: u8 = 6;
    pub const ROW_HEIGHT: f32 = 28.0;
    pub const STATUS_HEIGHT: f32 = 24.0;

    pub fn font_body() -> egui::FontId {
        egui::FontId::proportional(13.0)
    }

    pub fn font_row() -> egui::FontId {
        egui::FontId::proportional(12.5)
    }

    pub fn font_label() -> egui::FontId {
        egui::FontId::proportional(10.5)
    }

    /// Install the bundled UI (Inter) and mono (JetBrains Mono) fonts.
    ///
    /// Must be called once at startup: rebuilding the font atlas every frame is
    /// expensive, so this is deliberately separate from [`Theme::apply`].
    pub fn install_fonts(ctx: &Context) {
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "inter".to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
                "../../assets/Inter.ttf"
            ))),
        );
        fonts.font_data.insert(
            "jbmono".to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
                "../../assets/JetBrainsMono.ttf"
            ))),
        );
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            family.insert(0, "inter".to_owned());
        }
        if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            family.insert(0, "jbmono".to_owned());
        }
        ctx.set_fonts(fonts);
    }

    pub fn apply(ctx: &Context) {
        Self::apply_mode(ctx, ThemeMode::from_settings());
    }

    pub fn apply_mode(ctx: &Context, mode: ThemeMode) {
        let mut visuals = match mode {
            ThemeMode::Dark => Visuals::dark(),
            ThemeMode::Light => Visuals::light(),
        };

        let (_bg, panel, elevated, border, text, row_selected, log_bg) = match mode {
            ThemeMode::Dark => (
                Self::BG,
                Self::PANEL,
                Self::PANEL_ELEVATED,
                Self::BORDER,
                Self::TEXT,
                Self::ROW_SELECTED,
                Self::LOG_BG,
            ),
            ThemeMode::Light => (
                Self::LIGHT_BG,
                Self::LIGHT_PANEL,
                Self::LIGHT_PANEL_ELEVATED,
                Self::LIGHT_BORDER,
                Self::LIGHT_TEXT,
                Self::LIGHT_ROW_SELECTED,
                Self::LIGHT_LOG_BG,
            ),
        };

        visuals.panel_fill = panel;
        visuals.window_fill = elevated;
        visuals.extreme_bg_color = match mode {
            ThemeMode::Dark => Self::INPUT_BG,
            ThemeMode::Light => Self::LIGHT_PANEL,
        };
        let _ = _bg;
        visuals.faint_bg_color = match mode {
            ThemeMode::Dark => Self::ROW_STRIPE,
            ThemeMode::Light => Color32::from_rgb(0xf8, 0xf8, 0xf8),
        };
        visuals.widgets.noninteractive.bg_fill = panel;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Self::TEXT_BRIGHT);
        visuals.widgets.inactive.bg_fill = elevated;
        visuals.widgets.inactive.weak_bg_fill = elevated;
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.hovered.bg_fill = match mode {
            ThemeMode::Dark => Color32::from_rgb(48, 54, 62),
            ThemeMode::Light => Color32::from_rgb(220, 226, 234),
        };
        visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Self::ACCENT_DIM);
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.active.bg_fill = Self::ACCENT_DIM;
        visuals.widgets.active.weak_bg_fill = Self::ACCENT_DIM;
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.open.corner_radius = egui::CornerRadius::same(6);
        visuals.selection.bg_fill = row_selected;
        visuals.selection.stroke = Stroke::new(1.0_f32, text);
        // Lens-style tables are plain with hover/selection, not zebra-striped.
        visuals.striped = false;
        visuals.hyperlink_color = Self::LINK;
        visuals.warn_fg_color = Self::WARNING;
        visuals.error_fg_color = Self::ERROR;
        visuals.override_text_color = Some(text);
        visuals.code_bg_color = match mode {
            ThemeMode::Dark => Self::ROW_STRIPE,
            ThemeMode::Light => Color32::from_rgb(0xf4, 0xf5, 0xf5),
        };
        visuals.window_stroke = Stroke::new(1.0_f32, Self::BORDER_STRONG);
        visuals.window_corner_radius = egui::CornerRadius::same(10);
        visuals.menu_corner_radius = egui::CornerRadius::same(8);
        visuals.window_shadow = egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(90),
        };
        ctx.set_visuals(visuals);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating = true;
        style.spacing.menu_margin = egui::Margin::same(6);
        style.spacing.window_margin = egui::Margin::same(10);
        style.text_styles = [
            (
                egui::TextStyle::Heading,
                egui::FontId::new(19.0, egui::FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Body,
                egui::FontId::new(13.5, egui::FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Monospace,
                egui::FontId::new(12.5, egui::FontFamily::Monospace),
            ),
            (
                egui::TextStyle::Button,
                egui::FontId::new(13.0, egui::FontFamily::Proportional),
            ),
            (
                egui::TextStyle::Small,
                egui::FontId::new(11.0, egui::FontFamily::Proportional),
            ),
        ]
        .into();
        ctx.set_style(style);

        let _ = log_bg;
    }

    pub fn status_color(status: &str) -> Color32 {
        let lower = status.to_lowercase();
        if lower.contains("running")
            || lower.contains("available")
            || lower.contains("complete")
            || lower.contains("succeeded")
            || lower.contains("ready")
            || lower.contains("active")
            || lower == "true"
        {
            Self::SUCCESS
        } else if lower.contains("fail") || lower.contains("error") {
            Self::ERROR
        } else if lower.contains("progress") || lower.contains("pending") || lower.contains("idle")
        {
            Self::WARNING
        } else {
            Self::TEXT_MUTED
        }
    }
}
