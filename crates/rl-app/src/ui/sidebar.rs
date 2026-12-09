use egui::Ui;
use rl_core::{FavoriteResource, ResourceKind};

use crate::ui::icons::Icon;
use crate::ui::theme::Theme;
use crate::ui::widgets;

#[derive(Debug, Default)]
pub struct SidebarAction {
    pub selected_favorite: Option<FavoriteResource>,
    pub unpin_favorite: Option<FavoriteResource>,
}

pub struct SidebarState {
    pub show_overview: bool,
    pub selected_kind: ResourceKind,
    pub workloads_open: bool,
    pub config_open: bool,
    pub network_open: bool,
    pub storage_open: bool,
    pub access_open: bool,
    pub cluster_open: bool,
    pub helm_open: bool,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            show_overview: false,
            selected_kind: ResourceKind::Pod,
            workloads_open: true,
            config_open: true,
            network_open: true,
            storage_open: true,
            access_open: false,
            cluster_open: false,
            helm_open: true,
        }
    }
}

pub fn show(
    ui: &mut Ui,
    state: &mut SidebarState,
    context: &str,
    favorites: &[FavoriteResource],
) -> SidebarAction {
    let mut action = SidebarAction::default();

    ui.add_space(10.0);

    egui::Frame::new()
        .fill(Theme::SIDEBAR_LOGO)
        .corner_radius(egui::CornerRadius::same(Theme::RADIUS_M))
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                egui::RichText::new(truncate(context, 26))
                    .size(11.0)
                    .color(Theme::TEXT),
            );
        })
        .response
        .on_hover_text(context);
    ui.add_space(4.0);

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;

        widgets::section_label(ui, "Favorites");
        if favorites.is_empty() {
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new("  none yet")
                    .size(11.0)
                    .color(Theme::TEXT_MUTED),
            );
            ui.add_space(4.0);
        } else {
            for fav in favorites {
                let label = format!("{} · {}", fav.kind, fav.name);
                let resp = widgets::nav_row(ui, &label, false, true);
                if resp.clicked() {
                    action.selected_favorite = Some(fav.clone());
                }
                resp.context_menu(|ui| {
                    if ui.button("Unpin").clicked() {
                        action.unpin_favorite = Some(fav.clone());
                        ui.close_menu();
                    }
                });
            }
            ui.add_space(4.0);
        }

        group(
            ui,
            state,
            Icon::Workloads,
            "Workloads",
            SidebarGroup::Workloads,
        );
        group(ui, state, Icon::Config, "Config", SidebarGroup::Config);
        group(ui, state, Icon::Network, "Network", SidebarGroup::Network);
        group(ui, state, Icon::Storage, "Storage", SidebarGroup::Storage);
        group(ui, state, Icon::Access, "Access", SidebarGroup::Access);
        group(ui, state, Icon::Cluster, "Cluster", SidebarGroup::Cluster);

        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new("Events")
                    .size(12.5)
                    .color(Theme::TEXT_MUTED),
            );
        });

        group(ui, state, Icon::Helm, "Helm", SidebarGroup::Helm);

        if widgets::nav_row(
            ui,
            "Custom Resources",
            state.selected_kind == ResourceKind::Crd,
            false,
        )
        .clicked()
        {
            state.show_overview = false;
            state.selected_kind = ResourceKind::Crd;
        }
    });

    action
}

#[derive(Clone, Copy)]
enum SidebarGroup {
    Workloads,
    Config,
    Network,
    Storage,
    Access,
    Cluster,
    Helm,
}

fn group(ui: &mut Ui, state: &mut SidebarState, icon: Icon, label: &str, group: SidebarGroup) {
    let open = match group {
        SidebarGroup::Workloads => state.workloads_open,
        SidebarGroup::Config => state.config_open,
        SidebarGroup::Network => state.network_open,
        SidebarGroup::Storage => state.storage_open,
        SidebarGroup::Access => state.access_open,
        SidebarGroup::Cluster => state.cluster_open,
        SidebarGroup::Helm => state.helm_open,
    };
    if widgets::group_header(ui, icon, label, open) {
        match group {
            SidebarGroup::Workloads => state.workloads_open = !open,
            SidebarGroup::Config => state.config_open = !open,
            SidebarGroup::Network => state.network_open = !open,
            SidebarGroup::Storage => state.storage_open = !open,
            SidebarGroup::Access => state.access_open = !open,
            SidebarGroup::Cluster => state.cluster_open = !open,
            SidebarGroup::Helm => state.helm_open = !open,
        }
    }
    if !open {
        return;
    }

    let kinds: &[ResourceKind] = match group {
        SidebarGroup::Workloads => &[
            ResourceKind::Pod,
            ResourceKind::Deployment,
            ResourceKind::StatefulSet,
            ResourceKind::Job,
            ResourceKind::CronJob,
        ],
        SidebarGroup::Config => &[ResourceKind::ConfigMap, ResourceKind::Secret],
        SidebarGroup::Network => &[
            ResourceKind::Service,
            ResourceKind::Ingress,
            ResourceKind::NetworkPolicy,
        ],
        SidebarGroup::Storage => &[
            ResourceKind::PersistentVolumeClaim,
            ResourceKind::StorageClass,
        ],
        SidebarGroup::Access => &[
            ResourceKind::Role,
            ResourceKind::RoleBinding,
            ResourceKind::ClusterRole,
            ResourceKind::ClusterRoleBinding,
        ],
        SidebarGroup::Cluster => &[ResourceKind::Namespace, ResourceKind::Node],
        SidebarGroup::Helm => &[ResourceKind::HelmRelease],
    };

    if matches!(group, SidebarGroup::Workloads)
        && widgets::nav_row_icon(ui, Icon::Overview, "Overview", state.show_overview, true)
            .clicked()
    {
        state.show_overview = true;
    }

    for kind in kinds {
        let active = !state.show_overview && state.selected_kind == *kind;
        if widgets::nav_row_icon(ui, kind_icon(*kind), kind.label(), active, true).clicked() {
            state.show_overview = false;
            state.selected_kind = *kind;
        }
    }

    if matches!(group, SidebarGroup::Network) {
        ui.label(
            egui::RichText::new("Port Forwarding")
                .size(11.0)
                .color(Theme::TEXT_MUTED),
        );
    }
}

fn kind_icon(kind: ResourceKind) -> Icon {
    match kind {
        ResourceKind::Pod => Icon::Pod,
        ResourceKind::ConfigMap => Icon::Config,
        ResourceKind::Secret => Icon::Lock,
        ResourceKind::Service | ResourceKind::NetworkPolicy => Icon::Network,
        ResourceKind::Ingress => Icon::Ingress,
        ResourceKind::PersistentVolumeClaim | ResourceKind::StorageClass => Icon::Storage,
        ResourceKind::Role
        | ResourceKind::RoleBinding
        | ResourceKind::ClusterRole
        | ResourceKind::ClusterRoleBinding => Icon::Access,
        ResourceKind::Namespace => Icon::Namespace,
        ResourceKind::Node => Icon::Node,
        ResourceKind::HelmRelease => Icon::Helm,
        ResourceKind::Crd => Icon::Crds,
        _ => Icon::Workloads,
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}...", &s[..max.saturating_sub(3)])
    }
}

pub fn show_workload_tabs(ui: &mut Ui, state: &mut SidebarState) {
    ui.horizontal(|ui| {
        if widgets::tab(ui, state.show_overview, "Overview") {
            state.show_overview = true;
            state.selected_kind = ResourceKind::Pod;
        }
        for kind in ResourceKind::WORKLOAD_TABS {
            let active = !state.show_overview && state.selected_kind == kind;
            if widgets::tab(ui, active, kind.label().trim_end_matches('s')) {
                state.show_overview = false;
                state.selected_kind = kind;
            }
        }
    });
    ui.add_space(2.0);
    let rect = ui.max_rect();
    ui.painter().hline(
        rect.left()..=rect.right(),
        rect.bottom() - 1.0,
        egui::Stroke::new(1.0_f32, Theme::BORDER),
    );
}
