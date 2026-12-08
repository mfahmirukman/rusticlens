//! Shared imports for the app submodules.
#![allow(unused_imports)]

pub(crate) use std::collections::{HashMap, VecDeque};
pub(crate) use std::process::Child;
pub(crate) use std::sync::Arc;

pub(crate) use ratatui::layout::Rect;

pub(crate) use rl_core::{
    config::context_is_usable, format_events_text, format_metrics_text, load_cluster_cache,
    load_settings, save_cluster_cache, save_settings, ClusterCache, ClusterDashboard,
    ClusterManager, ContainerInfo, CrdTarget, FavoriteResource, PortForwardHandle, ResourceKind,
    ResourceRow, LOG_BUFFER_MAX_LINES,
};
pub(crate) use tokio::sync::{mpsc, RwLock};
pub(crate) use tokio::task::JoinHandle;
