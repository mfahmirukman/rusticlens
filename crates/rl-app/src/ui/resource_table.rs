use std::cmp::Ordering;
use std::collections::HashSet;

use egui::{Color32, Ui};
use egui_extras::{Column, TableBuilder};
use rl_core::{ClusterDashboard, ContainerInfo, ResourceKind, ResourceRow};

use crate::ui::cronjob_menu::show_cronjob_context_menu;
use crate::ui::deployment_menu::show_deployment_context_menu;
use crate::ui::generic_menu::show_generic_context_menu;
use crate::ui::pod_menu::show_pod_context_menu;
use crate::ui::service_menu::show_service_context_menu;
use crate::ui::statefulset_menu::show_statefulset_context_menu;
use crate::ui::theme::Theme;
use crate::ui::widgets;

pub struct TableState {
    pub selected: Option<RowKey>,
    pub checked: HashSet<RowKey>,
    pub filter: String,
    pub sort: SortState,
    /// Body row height. The header stays fixed; compact = 24px, comfortable = 28px.
    pub row_height: f32,
}

impl Default for TableState {
    fn default() -> Self {
        Self {
            selected: None,
            checked: HashSet::new(),
            filter: String::new(),
            sort: SortState::default(),
            row_height: Theme::ROW_HEIGHT,
        }
    }
}

/// Stable row identity. Indices shift when the list is sorted, filtered or
/// refreshed; the name+namespace pair does not.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RowKey {
    pub namespace: String,
    pub name: String,
}

impl RowKey {
    pub fn of(row: &ResourceRow) -> Self {
        Self {
            namespace: row.namespace.clone(),
            name: row.name.clone(),
        }
    }

    fn matches(&self, row: &ResourceRow) -> bool {
        self.namespace == row.namespace && self.name == row.name
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortColumn {
    Name,
    Namespace,
    Status,
    Ready,
    Age,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SortState {
    pub column: Option<SortColumn>,
    pub ascending: bool,
}

impl SortState {
    fn toggle(&mut self, column: SortColumn) {
        if self.column == Some(column) {
            self.ascending = !self.ascending;
        } else {
            self.column = Some(column);
            self.ascending = true;
        }
    }
}

impl TableState {
    pub fn is_selected(&self, row: &ResourceRow) -> bool {
        self.selected.as_ref().is_some_and(|key| key.matches(row))
    }

    pub fn select(&mut self, row: &ResourceRow) {
        self.selected = Some(RowKey::of(row));
    }

    /// Index into `rows` for the current selection, if it still exists.
    pub fn selected_index(&self, rows: &[ResourceRow]) -> Option<usize> {
        let key = self.selected.as_ref()?;
        rows.iter().position(|row| key.matches(row))
    }

    pub fn selected_row<'a>(&self, rows: &'a [ResourceRow]) -> Option<&'a ResourceRow> {
        self.selected_index(rows).and_then(|idx| rows.get(idx))
    }

    pub fn selected_name<'a>(&self, rows: &'a [ResourceRow]) -> Option<&'a str> {
        self.selected_row(rows).map(|row| row.name.as_str())
    }

    /// Drop the selection once the row disappears from the snapshot.
    pub fn reconcile(&mut self, rows: &[ResourceRow]) {
        if self.selected_index(rows).is_none() {
            self.selected = None;
        }
    }
}

#[derive(Debug, Clone)]
pub enum RowContextAction {
    Logs { container: Option<String> },
    Shell { container: Option<String> },
    Attach { container: Option<String> },
    Edit,
    Delete,
    ForceDelete,
    Trigger,
    Suspend,
    Resume,
    Restart,
    Scale,
    PinFavorite,
    PortForward { remote_port: u16 },
}

pub struct ListHeader<'a> {
    pub kind: ResourceKind,
    pub row_count: usize,
    pub namespace: &'a str,
    pub namespaces: &'a [String],
    pub filter: &'a mut String,
    pub on_namespace: &'a mut dyn FnMut(String),
}

pub fn show_header(ui: &mut Ui, header: ListHeader<'_>) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(header.kind.label())
                .size(15.0)
                .strong()
                .color(Theme::TEXT_BRIGHT),
        );
        widgets::chip(ui, &format!("{} items", header.row_count), Theme::ACCENT);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::ComboBox::from_id_salt("list_namespace")
                .selected_text(egui::RichText::new(header.namespace).size(12.0))
                .width(170.0)
                .show_ui(ui, |ui| {
                    for ns in header.namespaces {
                        if ui.selectable_label(header.namespace == ns, ns).clicked() {
                            (header.on_namespace)(ns.clone());
                        }
                    }
                });
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(Theme::INPUT_BG)
                .stroke(egui::Stroke::new(1.0_f32, Theme::BORDER))
                .corner_radius(egui::CornerRadius::same(Theme::RADIUS_S))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(header.filter)
                            .frame(false)
                            .hint_text(format!("Filter {}...", header.kind.label()))
                            .desired_width(190.0),
                    );
                });
            if !header.filter.is_empty()
                && ui
                    .small_button("clear")
                    .on_hover_text("Clear filter")
                    .clicked()
            {
                header.filter.clear();
            }
        });
    });
    ui.add_space(6.0);
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    kind: ResourceKind,
    rows: &[ResourceRow],
    state: &mut TableState,
    namespace: &str,
    namespaces: &[String],
    pod_containers: &[ContainerInfo],
    menu_containers_pod: Option<&str>,
    on_namespace: &mut impl FnMut(String),
    on_pod_menu_open: &mut impl FnMut(&str),
) -> Option<(usize, RowContextAction)> {
    let filtered_len = rows
        .iter()
        .filter(|row| row_matches_filter(row, &state.filter))
        .count();

    show_header(
        ui,
        ListHeader {
            kind,
            row_count: filtered_len,
            namespace,
            namespaces,
            filter: &mut state.filter,
            on_namespace,
        },
    );

    let filter = state.filter.to_lowercase();
    let mut filtered: Vec<(usize, &ResourceRow)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| filter.is_empty() || row.name.to_lowercase().contains(&filter))
        .collect();

    if let Some(column) = state.sort.column {
        filtered.sort_by(|(_, a), (_, b)| {
            let ord = sort_cmp(a, b, column);
            let ord = if state.sort.ascending {
                ord
            } else {
                ord.reverse()
            };
            ord.then_with(|| a.name.cmp(&b.name))
        });
    }

    if filtered.is_empty() {
        widgets::empty_state(
            ui,
            crate::ui::icons::Icon::Search,
            "No resources",
            "Nothing matches the filter or namespace. Clear it or pick another namespace.",
        );
        return None;
    }

    state.reconcile(rows);

    match kind {
        ResourceKind::Deployment => show_deployment_table(ui, &filtered, state, &mut None, false),
        ResourceKind::CronJob => show_cronjob_table(ui, &filtered, state, &mut None, false),
        ResourceKind::Pod => show_pod_table(
            ui,
            &filtered,
            state,
            pod_containers,
            menu_containers_pod,
            &mut None,
            false,
            on_pod_menu_open,
        ),
        ResourceKind::Service => show_service_table(ui, &filtered, state, &mut None, false),
        _ => show_default_table(ui, kind, &filtered, state, &mut None, false),
    }
}

/// Jobs owned by the selected CronJob (Freelens detail strip below the main table).
pub fn show_cronjob_jobs(ui: &mut Ui, cronjob_name: &str, job_rows: &[ResourceRow]) {
    let owned: Vec<&ResourceRow> = job_rows
        .iter()
        .filter(|row| row.owner == cronjob_name)
        .collect();

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Jobs")
                .size(16.0)
                .strong()
                .color(Theme::TEXT),
        );
        ui.label(egui::RichText::new(format!("{} items", owned.len())).color(Theme::TEXT_MUTED));
    });
    ui.add_space(4.0);

    if owned.is_empty() {
        ui.label(egui::RichText::new("No jobs for this CronJob.").color(Theme::TEXT_MUTED));
        return;
    }

    TableBuilder::new(ui)
        .resizable(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::auto().at_least(200.0))
        .column(Column::auto().at_least(100.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(50.0))
        .column(Column::auto().at_least(80.0))
        .header(Theme::ROW_HEIGHT, |mut header| {
            header.col(|ui| header_cell(ui, "Name"));
            header.col(|ui| header_cell(ui, "Namespace"));
            header.col(|ui| header_cell(ui, "Completions"));
            header.col(|ui| header_cell(ui, "Age"));
            header.col(|ui| header_cell(ui, "Status"));
        })
        .body(|body| {
            body.rows(Theme::ROW_HEIGHT, owned.len(), |mut row| {
                let resource = owned[row.index()];
                row.col(|ui| {
                    text_cell(ui, &resource.name, false, Some(Theme::TEXT));
                });
                row.col(|ui| {
                    text_cell(ui, &resource.namespace, false, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.ready, false, None));
                row.col(|ui| text_cell(ui, &resource.age, false, None));
                row.col(|ui| status_cell(ui, &resource.status, false));
            });
        });
}

fn show_service_table(
    ui: &mut Ui,
    filtered: &[(usize, &ResourceRow)],
    state: &mut TableState,
    context_action: &mut Option<(usize, RowContextAction)>,
    inline_menu: bool,
) -> Option<(usize, RowContextAction)> {
    let mut action = context_action.clone();
    let mut sort = state.sort;
    TableBuilder::new(ui)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::auto().at_least(28.0))
        .column(Column::auto().at_least(200.0))
        .column(Column::auto().at_least(120.0))
        .column(Column::auto().at_least(90.0))
        .column(Column::auto().at_least(110.0))
        .column(Column::auto().at_least(100.0))
        .column(Column::auto().at_least(140.0))
        .column(Column::auto().at_least(50.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(36.0))
        .header(Theme::ROW_HEIGHT, |mut header| {
            header.col(|ui| header_cell(ui, ""));
            header.col(|ui| sortable_header(ui, "Name", SortColumn::Name, &mut sort));
            header.col(|ui| sortable_header(ui, "Namespace", SortColumn::Namespace, &mut sort));
            header.col(|ui| header_cell(ui, "Type"));
            header.col(|ui| header_cell(ui, "Cluster IP"));
            header.col(|ui| header_cell(ui, "External IP"));
            header.col(|ui| header_cell(ui, "Ports"));
            header.col(|ui| sortable_header(ui, "Age", SortColumn::Age, &mut sort));
            header.col(|ui| sortable_header(ui, "Status", SortColumn::Status, &mut sort));
            header.col(|ui| header_cell(ui, ""));
        })
        .body(|body| {
            body.rows(state.row_height, filtered.len(), |mut row| {
                let row_index = row.index();
                let (original_idx, resource) = filtered[row_index];
                let selected = state.is_selected(resource);
                row.set_selected(selected);

                row.col(|ui| checkbox_cell(ui, resource, state));
                row.col(|ui| {
                    name_cell(ui, &resource.name, selected, || {
                        state.select(resource);
                    });
                });
                row.col(|ui| {
                    text_cell(ui, &resource.namespace, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.service_type, selected, None));
                row.col(|ui| text_cell(ui, &resource.cluster_ip, selected, None));
                row.col(|ui| text_cell(ui, &resource.external_ip, selected, None));
                row.col(|ui| text_cell(ui, &resource.ports, selected, None));
                row.col(|ui| text_cell(ui, &resource.age, selected, None));
                row.col(|ui| status_cell(ui, &resource.status, selected));
                row.col(|ui| {
                    let ports = resource.service_ports.clone();
                    action_menu_cell(ui, original_idx, selected, &mut action, |ui, idx, act| {
                        show_service_context_menu(ui, idx, &ports, act);
                    });
                });

                let row_resp = row.response();
                handle_row_interaction(&row_resp, resource, state, &mut action);
                let ports = resource.service_ports.clone();
                row_resp.context_menu(|ui| {
                    show_service_context_menu(ui, original_idx, &ports, &mut action);
                });
            });
        });
    state.sort = sort;
    if inline_menu {
        action
    } else {
        std::mem::take(&mut action)
    }
}

fn show_deployment_table(
    ui: &mut Ui,
    filtered: &[(usize, &ResourceRow)],
    state: &mut TableState,
    context_action: &mut Option<(usize, RowContextAction)>,
    inline_menu: bool,
) -> Option<(usize, RowContextAction)> {
    let mut action = context_action.clone();
    let mut sort = state.sort;
    TableBuilder::new(ui)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::auto().at_least(28.0))
        .column(Column::auto().at_least(180.0))
        .column(Column::auto().at_least(100.0))
        .column(Column::auto().at_least(60.0))
        .column(Column::auto().at_least(80.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(50.0))
        .column(Column::auto().at_least(36.0))
        .header(Theme::ROW_HEIGHT, |mut header| {
            header.col(|ui| header_cell(ui, ""));
            header.col(|ui| sortable_header(ui, "Name", SortColumn::Name, &mut sort));
            header.col(|ui| sortable_header(ui, "Namespace", SortColumn::Namespace, &mut sort));
            header.col(|ui| sortable_header(ui, "Ready", SortColumn::Ready, &mut sort));
            header.col(|ui| header_cell(ui, "Up-to-date"));
            header.col(|ui| header_cell(ui, "Available"));
            header.col(|ui| sortable_header(ui, "Age", SortColumn::Age, &mut sort));
            header.col(|ui| header_cell(ui, ""));
        })
        .body(|body| {
            body.rows(state.row_height, filtered.len(), |mut row| {
                let row_index = row.index();
                let (original_idx, resource) = filtered[row_index];
                let selected = state.is_selected(resource);
                row.set_selected(selected);

                row.col(|ui| checkbox_cell(ui, resource, state));
                row.col(|ui| {
                    name_cell(ui, &resource.name, selected, || {
                        state.select(resource);
                    });
                });
                row.col(|ui| {
                    text_cell(ui, &resource.namespace, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.ready, selected, None));
                row.col(|ui| text_cell(ui, &resource.up_to_date, selected, None));
                row.col(|ui| text_cell(ui, &resource.active, selected, None));
                row.col(|ui| text_cell(ui, &resource.age, selected, None));
                row.col(|ui| {
                    action_menu_cell(ui, original_idx, selected, &mut action, |ui, idx, act| {
                        show_deployment_context_menu(ui, idx, act);
                    });
                });

                let row_resp = row.response();
                handle_row_interaction(&row_resp, resource, state, &mut action);
                row_resp.context_menu(|ui| {
                    show_deployment_context_menu(ui, original_idx, &mut action);
                });
            });
        });
    state.sort = sort;
    if inline_menu {
        action
    } else {
        std::mem::take(&mut action)
    }
}

fn show_cronjob_table(
    ui: &mut Ui,
    filtered: &[(usize, &ResourceRow)],
    state: &mut TableState,
    context_action: &mut Option<(usize, RowContextAction)>,
    inline_menu: bool,
) -> Option<(usize, RowContextAction)> {
    let mut action = context_action.clone();
    let mut sort = state.sort;
    TableBuilder::new(ui)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::auto().at_least(28.0))
        .column(Column::auto().at_least(200.0))
        .column(Column::auto().at_least(100.0))
        .column(Column::auto().at_least(90.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(60.0))
        .column(Column::auto().at_least(50.0))
        .column(Column::auto().at_least(90.0))
        .column(Column::auto().at_least(50.0))
        .column(Column::auto().at_least(36.0))
        .header(Theme::ROW_HEIGHT, |mut header| {
            header.col(|ui| header_cell(ui, ""));
            header.col(|ui| sortable_header(ui, "Name", SortColumn::Name, &mut sort));
            header.col(|ui| sortable_header(ui, "Namespace", SortColumn::Namespace, &mut sort));
            header.col(|ui| header_cell(ui, "Schedule"));
            header.col(|ui| header_cell(ui, "Timezone"));
            header.col(|ui| header_cell(ui, "Resumed"));
            header.col(|ui| header_cell(ui, "Active"));
            header.col(|ui| header_cell(ui, "Last schedule"));
            header.col(|ui| sortable_header(ui, "Age", SortColumn::Age, &mut sort));
            header.col(|ui| header_cell(ui, ""));
        })
        .body(|body| {
            body.rows(state.row_height, filtered.len(), |mut row| {
                let row_index = row.index();
                let (original_idx, resource) = filtered[row_index];
                let selected = state.is_selected(resource);
                let resumed = resource.resumed == "True";
                row.set_selected(selected);

                row.col(|ui| checkbox_cell(ui, resource, state));
                row.col(|ui| {
                    name_cell(ui, &resource.name, selected, || {
                        state.select(resource);
                    });
                });
                row.col(|ui| {
                    text_cell(ui, &resource.namespace, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.schedule, selected, None));
                row.col(|ui| text_cell(ui, &resource.timezone, selected, None));
                row.col(|ui| resumed_cell(ui, &resource.resumed, selected));
                row.col(|ui| text_cell(ui, &resource.active, selected, None));
                row.col(|ui| text_cell(ui, &resource.last_schedule, selected, None));
                row.col(|ui| text_cell(ui, &resource.age, selected, None));
                row.col(|ui| {
                    action_menu_cell(ui, original_idx, selected, &mut action, |ui, idx, act| {
                        show_cronjob_context_menu(ui, idx, resumed, act);
                    });
                });

                let row_resp = row.response();
                handle_row_interaction(&row_resp, resource, state, &mut action);
                row_resp.context_menu(|ui| {
                    show_cronjob_context_menu(ui, original_idx, resumed, &mut action);
                });
            });
        });
    state.sort = sort;
    if inline_menu {
        action
    } else {
        std::mem::take(&mut action)
    }
}

#[allow(clippy::too_many_arguments)]
fn show_pod_table(
    ui: &mut Ui,
    filtered: &[(usize, &ResourceRow)],
    state: &mut TableState,
    pod_containers: &[ContainerInfo],
    menu_containers_pod: Option<&str>,
    context_action: &mut Option<(usize, RowContextAction)>,
    inline_menu: bool,
    on_pod_menu_open: &mut impl FnMut(&str),
) -> Option<(usize, RowContextAction)> {
    let mut action = context_action.clone();
    let mut sort = state.sort;
    TableBuilder::new(ui)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::auto().at_least(180.0))
        .column(Column::auto().at_least(100.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(60.0))
        .column(Column::auto().at_least(60.0))
        .column(Column::auto().at_least(60.0))
        .column(Column::auto().at_least(90.0))
        .column(Column::auto().at_least(50.0))
        .column(Column::auto().at_least(80.0))
        .header(Theme::ROW_HEIGHT, |mut header| {
            header.col(|ui| sortable_header(ui, "Name", SortColumn::Name, &mut sort));
            header.col(|ui| sortable_header(ui, "Namespace", SortColumn::Namespace, &mut sort));
            header.col(|ui| sortable_header(ui, "Containers", SortColumn::Ready, &mut sort));
            header.col(|ui| header_cell(ui, "CPU"));
            header.col(|ui| header_cell(ui, "Memory"));
            header.col(|ui| header_cell(ui, "Restarts"));
            header.col(|ui| header_cell(ui, "Controlled By"));
            header.col(|ui| sortable_header(ui, "Age", SortColumn::Age, &mut sort));
            header.col(|ui| sortable_header(ui, "Status", SortColumn::Status, &mut sort));
        })
        .body(|body| {
            body.rows(state.row_height, filtered.len(), |mut row| {
                let row_index = row.index();
                let (original_idx, resource) = filtered[row_index];
                let selected = state.is_selected(resource);
                row.set_selected(selected);

                row.col(|ui| {
                    name_cell(ui, &resource.name, selected, || {
                        state.select(resource);
                    });
                });
                row.col(|ui| {
                    text_cell(ui, &resource.namespace, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.ready, selected, None));
                row.col(|ui| {
                    text_cell(ui, &resource.cpu, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| {
                    text_cell(ui, &resource.memory, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.restarts, selected, None));
                row.col(|ui| {
                    text_cell(
                        ui,
                        &resource.controlled_by,
                        selected,
                        Some(Theme::TEXT_MUTED),
                    );
                });
                row.col(|ui| text_cell(ui, &resource.age, selected, None));
                row.col(|ui| status_cell(ui, &resource.status, selected));

                let row_resp = row.response();
                if row_resp.double_clicked() {
                    state.select(resource);
                    action = Some((original_idx, RowContextAction::Logs { container: None }));
                } else if row_resp.clicked() {
                    state.select(resource);
                }

                let menu_containers = if menu_containers_pod == Some(resource.name.as_str()) {
                    pod_containers
                } else {
                    &[] as &[ContainerInfo]
                };
                row_resp.context_menu(|ui| {
                    show_pod_context_menu(
                        ui,
                        original_idx,
                        &resource.name,
                        menu_containers,
                        &mut action,
                        on_pod_menu_open,
                    );
                });
            });
        });
    state.sort = sort;
    if inline_menu {
        action
    } else {
        std::mem::take(&mut action)
    }
}

fn show_default_table(
    ui: &mut Ui,
    kind: ResourceKind,
    filtered: &[(usize, &ResourceRow)],
    state: &mut TableState,
    context_action: &mut Option<(usize, RowContextAction)>,
    inline_menu: bool,
) -> Option<(usize, RowContextAction)> {
    let mut action = context_action.clone();
    let show_metrics = kind == ResourceKind::Pod;
    let mut sort = state.sort;
    let ready_label = if kind == ResourceKind::HorizontalPodAutoscaler {
        "Replicas"
    } else {
        "Ready"
    };
    let widths: &[f32] = if show_metrics {
        &[180.0, 100.0, 70.0, 60.0, 60.0, 60.0, 160.0, 50.0, 80.0]
    } else {
        &[180.0, 100.0, 80.0, 60.0, 160.0, 50.0, 80.0]
    };
    let mut builder = TableBuilder::new(ui)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
    for width in widths {
        builder = builder.column(Column::auto().at_least(*width));
    }
    builder
        .header(Theme::ROW_HEIGHT, |mut header| {
            header.col(|ui| sortable_header(ui, "Name", SortColumn::Name, &mut sort));
            header.col(|ui| sortable_header(ui, "Namespace", SortColumn::Namespace, &mut sort));
            header.col(|ui| {
                sortable_header(
                    ui,
                    if show_metrics {
                        "Containers"
                    } else {
                        ready_label
                    },
                    SortColumn::Ready,
                    &mut sort,
                )
            });
            if show_metrics {
                header.col(|ui| header_cell(ui, "CPU"));
                header.col(|ui| header_cell(ui, "Memory"));
            }
            header.col(|ui| header_cell(ui, "Restarts"));
            header.col(|ui| header_cell(ui, "Controlled By"));
            header.col(|ui| sortable_header(ui, "Age", SortColumn::Age, &mut sort));
            header.col(|ui| sortable_header(ui, "Status", SortColumn::Status, &mut sort));
        })
        .body(|body| {
            body.rows(state.row_height, filtered.len(), |mut row| {
                let row_index = row.index();
                let (original_idx, resource) = filtered[row_index];
                let selected = state.is_selected(resource);
                row.set_selected(selected);

                row.col(|ui| {
                    name_cell(ui, &resource.name, selected, || {
                        state.select(resource);
                    });
                });
                row.col(|ui| {
                    text_cell(ui, &resource.namespace, selected, Some(Theme::TEXT_MUTED));
                });
                row.col(|ui| text_cell(ui, &resource.ready, selected, None));
                if show_metrics {
                    row.col(|ui| {
                        text_cell(ui, &resource.cpu, selected, Some(Theme::TEXT_MUTED));
                    });
                    row.col(|ui| {
                        text_cell(ui, &resource.memory, selected, Some(Theme::TEXT_MUTED));
                    });
                }
                row.col(|ui| text_cell(ui, &resource.restarts, selected, None));
                row.col(|ui| {
                    text_cell(
                        ui,
                        &resource.controlled_by,
                        selected,
                        Some(Theme::TEXT_MUTED),
                    );
                });
                row.col(|ui| text_cell(ui, &resource.age, selected, None));
                row.col(|ui| status_cell(ui, &resource.status, selected));

                let row_resp = row.response();
                if row_resp.clicked() {
                    state.select(resource);
                }
                if kind == ResourceKind::StatefulSet {
                    row_resp.context_menu(|ui| {
                        show_statefulset_context_menu(ui, original_idx, &mut action);
                    });
                } else if kind == ResourceKind::Deployment {
                    row_resp.context_menu(|ui| {
                        show_deployment_context_menu(ui, original_idx, &mut action);
                    });
                } else if kind != ResourceKind::Pod && kind != ResourceKind::CronJob {
                    row_resp.context_menu(|ui| {
                        show_generic_context_menu(ui, original_idx, &mut action, true);
                    });
                }
            });
        });
    state.sort = sort;
    if inline_menu {
        action
    } else {
        std::mem::take(&mut action)
    }
}

fn handle_row_interaction(
    row_resp: &egui::Response,
    resource: &ResourceRow,
    state: &mut TableState,
    _action: &mut Option<(usize, RowContextAction)>,
) {
    if row_resp.clicked() {
        state.select(resource);
    }
}

fn checkbox_cell(ui: &mut Ui, resource: &ResourceRow, state: &mut TableState) {
    let key = RowKey::of(resource);
    let mut checked = state.checked.contains(&key);
    if ui.checkbox(&mut checked, "").changed() {
        if checked {
            state.checked.insert(key);
        } else {
            state.checked.remove(&key);
        }
    }
}

fn action_menu_cell(
    ui: &mut Ui,
    row_idx: usize,
    selected: bool,
    action: &mut Option<(usize, RowContextAction)>,
    show_menu: impl FnOnce(&mut Ui, usize, &mut Option<(usize, RowContextAction)>),
) {
    let _ = selected;
    ui.menu_button(egui::RichText::new("...").size(16.0), |ui| {
        show_menu(ui, row_idx, action)
    });
}

fn row_matches_filter(row: &ResourceRow, filter: &str) -> bool {
    filter.is_empty() || row.name.to_lowercase().contains(&filter.to_lowercase())
}

fn header_cell(ui: &mut Ui, text: &str) {
    if text.is_empty() {
        ui.label("");
    } else {
        ui.label(
            egui::RichText::new(text)
                .size(11.0)
                .strong()
                .color(Theme::TEXT_MUTED),
        );
    }
}

fn sortable_header(ui: &mut Ui, text: &str, column: SortColumn, sort: &mut SortState) {
    let suffix = match sort.column {
        Some(active) if active == column => {
            if sort.ascending {
                " ▲"
            } else {
                " ▼"
            }
        }
        _ => "",
    };
    let label = egui::RichText::new(format!("{text}{suffix}"))
        .size(11.0)
        .strong()
        .color(Theme::TEXT_MUTED);
    let resp = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
    if resp.clicked() {
        sort.toggle(column);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

fn sort_cmp(a: &ResourceRow, b: &ResourceRow, column: SortColumn) -> Ordering {
    match column {
        SortColumn::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        SortColumn::Namespace => a
            .namespace
            .to_lowercase()
            .cmp(&b.namespace.to_lowercase())
            .then_with(|| a.name.cmp(&b.name)),
        SortColumn::Status => a.status.to_lowercase().cmp(&b.status.to_lowercase()),
        SortColumn::Ready => ready_rank(&a.ready).cmp(&ready_rank(&b.ready)),
        SortColumn::Age => age_seconds(&a.age).cmp(&age_seconds(&b.age)),
    }
}

/// `1/3` -> `(1, 3)`; anything unparseable sorts last.
fn ready_rank(text: &str) -> (u64, u64, bool) {
    let mut parts = text.split('/');
    let ready = parts.next().and_then(|v| v.trim().parse::<u64>().ok());
    let total = parts.next().and_then(|v| v.trim().parse::<u64>().ok());
    match (ready, total) {
        (Some(ready), Some(total)) => (ready, total, false),
        _ => (u64::MAX, u64::MAX, true),
    }
}

/// Inverse of `format_age` (`45s`, `12m`, `3h`, `2d`) as seconds.
fn age_seconds(text: &str) -> u64 {
    let text = text.trim();
    let (value, scale) = match text.chars().last() {
        Some('s') => (&text[..text.len() - 1], 1),
        Some('m') => (&text[..text.len() - 1], 60),
        Some('h') => (&text[..text.len() - 1], 3_600),
        Some('d') => (&text[..text.len() - 1], 86_400),
        _ => return u64::MAX,
    };
    value.parse::<u64>().map(|v| v * scale).unwrap_or(u64::MAX)
}

fn name_cell(ui: &mut Ui, name: &str, selected: bool, mut on_click: impl FnMut()) {
    let resp = if selected {
        ui.add(
            egui::Label::new(egui::RichText::new(name).strong().color(Theme::TEXT_BRIGHT))
                .sense(egui::Sense::click()),
        )
    } else {
        ui.add(
            egui::Label::new(egui::RichText::new(name).color(Theme::TEXT))
                .sense(egui::Sense::click()),
        )
    };
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        on_click();
    }
}

fn text_cell(ui: &mut Ui, text: &str, selected: bool, color: Option<Color32>) {
    if selected {
        ui.label(text);
    } else if let Some(color) = color {
        ui.label(egui::RichText::new(text).color(color));
    } else {
        ui.label(text);
    }
}

fn resumed_cell(ui: &mut Ui, resumed: &str, selected: bool) {
    let color = if resumed == "True" {
        Theme::status_color("running")
    } else {
        Theme::TEXT_MUTED
    };
    if selected {
        ui.label(resumed);
    } else {
        ui.label(egui::RichText::new(resumed).color(color));
    }
}

fn status_cell(ui: &mut Ui, status: &str, _selected: bool) {
    if status.is_empty() || status == "-" {
        ui.label(egui::RichText::new("-").color(Theme::TEXT_MUTED));
        return;
    }
    widgets::status(ui, status);
}

pub struct OverviewWorkloadCounts {
    pub deployments: usize,
    pub jobs: usize,
    pub cronjobs: usize,
}

pub fn show_overview(
    ui: &mut Ui,
    context: &str,
    namespace: &str,
    dashboard: Option<&ClusterDashboard>,
    pod_rows: &[ResourceRow],
    workload_counts: OverviewWorkloadCounts,
) {
    let deployment_count = workload_counts.deployments;
    let job_count = workload_counts.jobs;
    let cronjob_count = workload_counts.cronjobs;
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new("Cluster Overview")
            .size(18.0)
            .strong()
            .color(Theme::TEXT),
    );
    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(format!("Context: {context}"))
            .size(12.0)
            .color(Theme::TEXT_MUTED),
    );
    ui.label(
        egui::RichText::new(format!(
            "Namespace: {namespace} (workload counts below are namespace-scoped)"
        ))
        .size(12.0)
        .color(Theme::TEXT_MUTED),
    );
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        stat_card(ui, "Pods (ns)", pod_rows.len());
        stat_card(ui, "Deployments (ns)", deployment_count);
        stat_card(ui, "Jobs (ns)", job_count);
        stat_card(ui, "Cron Jobs (ns)", cronjob_count);
        let running = pod_rows
            .iter()
            .filter(|r| r.status.eq_ignore_ascii_case("running"))
            .count();
        stat_card(ui, "Running (ns)", running);
    });

    if let Some(dash) = dashboard {
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("Cluster-wide")
                .size(14.0)
                .strong()
                .color(Theme::TEXT),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            stat_card(ui, "All pods", dash.total_pods);
            stat_card(ui, "Running", dash.running_pods);
            stat_card(ui, "Pending", dash.pending_pods);
            stat_card(ui, "Failed", dash.failed_pods);
            stat_card(ui, "Nodes", dash.nodes.len());
        });

        ui.add_space(12.0);
        ui.label(
            egui::RichText::new("Node pressure")
                .strong()
                .color(Theme::ACCENT),
        );
        ui.add_space(4.0);

        if dash.nodes.is_empty() {
            ui.label(egui::RichText::new("No nodes found.").color(Theme::TEXT_MUTED));
        } else {
            TableBuilder::new(ui)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::auto().at_least(160.0))
                .column(Column::auto().at_least(60.0))
                .column(Column::auto().at_least(50.0))
                .column(Column::auto().at_least(70.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(90.0))
                .column(Column::auto().at_least(90.0))
                .header(Theme::ROW_HEIGHT, |mut header| {
                    header.col(|ui| header_cell(ui, "Node"));
                    header.col(|ui| header_cell(ui, "Ready"));
                    header.col(|ui| header_cell(ui, "Pods"));
                    header.col(|ui| header_cell(ui, "CPU alloc"));
                    header.col(|ui| header_cell(ui, "Mem alloc"));
                    header.col(|ui| header_cell(ui, "CPU cap"));
                    header.col(|ui| header_cell(ui, "Mem cap"));
                })
                .body(|body| {
                    body.rows(Theme::ROW_HEIGHT, dash.nodes.len(), |mut row| {
                        let node = &dash.nodes[row.index()];
                        row.col(|ui| text_cell(ui, &node.name, false, Some(Theme::TEXT)));
                        row.col(|ui| status_cell(ui, &node.ready, false));
                        row.col(|ui| text_cell(ui, &node.pods.to_string(), false, None));
                        row.col(|ui| text_cell(ui, &node.cpu_allocatable, false, None));
                        row.col(|ui| text_cell(ui, &node.memory_allocatable, false, None));
                        row.col(|ui| text_cell(ui, &node.cpu_capacity, false, None));
                        row.col(|ui| text_cell(ui, &node.memory_capacity, false, None));
                    });
                });
        }
    } else {
        ui.add_space(12.0);
        ui.label(egui::RichText::new("Loading cluster metrics...").color(Theme::TEXT_MUTED));
    }
}

fn stat_card(ui: &mut Ui, label: &str, value: usize) {
    egui::Frame::new()
        .fill(Theme::PANEL_ELEVATED)
        .stroke(egui::Stroke::new(1.0_f32, Theme::BORDER))
        .corner_radius(egui::CornerRadius::same(Theme::RADIUS_M))
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_width(96.0);
            ui.label(
                egui::RichText::new(label.to_uppercase())
                    .size(10.0)
                    .strong()
                    .color(Theme::TEXT_MUTED),
            );
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(value.to_string())
                    .size(22.0)
                    .strong()
                    .color(Theme::ACCENT),
            );
        });
    ui.add_space(8.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, namespace: &str, ready: &str, status: &str, age: &str) -> ResourceRow {
        ResourceRow::new(
            name.to_string(),
            namespace.to_string(),
            ready.to_string(),
            status.to_string(),
            "0".to_string(),
            age.to_string(),
        )
    }

    #[test]
    fn selection_follows_the_row_when_the_list_is_reordered() {
        let mut state = TableState::default();
        let rows = [
            row("a", "default", "1/1", "Running", "2m"),
            row("b", "default", "1/1", "Running", "3d"),
        ];
        state.select(&rows[1]);
        let reordered = [rows[1].clone(), rows[0].clone()];
        assert_eq!(state.selected_name(&reordered), Some("b"));
        assert_eq!(state.selected_index(&reordered), Some(0));
    }

    #[test]
    fn reconcile_drops_vanished_selection() {
        let mut state = TableState::default();
        let rows = [row("a", "default", "1/1", "Running", "2m")];
        state.select(&rows[0]);
        state.reconcile(&[]);
        assert!(state.selected.is_none());
    }

    #[test]
    fn toggle_flips_direction_for_the_same_column() {
        let mut sort = SortState::default();
        sort.toggle(SortColumn::Name);
        assert_eq!(
            sort,
            SortState {
                column: Some(SortColumn::Name),
                ascending: true
            }
        );
        sort.toggle(SortColumn::Name);
        assert!(!sort.ascending);
        sort.toggle(SortColumn::Age);
        assert_eq!(
            sort,
            SortState {
                column: Some(SortColumn::Age),
                ascending: true
            }
        );
    }

    #[test]
    fn age_orders_numerically_not_lexically() {
        assert!(age_seconds("45s") < age_seconds("12m"));
        assert!(age_seconds("12m") < age_seconds("3h"));
        assert!(age_seconds("3h") < age_seconds("2d"));
        assert_eq!(age_seconds("-"), u64::MAX);
    }

    #[test]
    fn ready_rank_orders_partial_rollouts_before_ready() {
        assert!(ready_rank("0/3") < ready_rank("3/3"));
        assert!(ready_rank("garbage") > ready_rank("9/9"));
    }

    #[test]
    fn status_sort_is_case_insensitive() {
        let a = row("a", "default", "1/1", "running", "2m");
        let b = row("b", "default", "1/1", "Pending", "2m");
        assert_eq!(sort_cmp(&a, &b, SortColumn::Status), Ordering::Greater);
    }
}
