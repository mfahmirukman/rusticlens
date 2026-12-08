//! Shared imports/constants for the UI modules.
#![allow(unused_imports)]

pub(crate) use ratatui::layout::*;
pub(crate) use ratatui::style::*;
pub(crate) use ratatui::text::*;
pub(crate) use ratatui::widgets::*;
pub(crate) use ratatui::Frame;

pub(crate) use crate::app::{
    ConnectionState, DetailTab, FocusPane, Overlay, SettingsCursor, TuiApp, ViewMode,
};
pub(crate) use crate::theme::ThemeColors;
pub(crate) use rl_core::{config::context_is_usable, ResourceCategory, ResourceKind};

// Base palette (dark). Theme toggle applies `colors(app)` in header/footer/overlays/overview.
pub(crate) const ACCENT: Color = Color::Rgb(0, 191, 165);
pub(crate) const MUTED: Color = Color::Rgb(140, 147, 158);
pub(crate) const ERROR: Color = Color::Rgb(244, 67, 54);
pub(crate) const MATCH_HIGHLIGHT: Color = Color::Rgb(255, 235, 59);
pub(crate) const MATCH_ACTIVE: Color = Color::Rgb(0, 96, 100);
pub(crate) const YANK_HIGHLIGHT: Color = Color::Rgb(45, 55, 72);
