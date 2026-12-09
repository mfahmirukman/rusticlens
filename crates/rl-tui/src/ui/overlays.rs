use super::prelude::*;
use super::*;

pub(super) fn draw_overlay(frame: &mut Frame, area: Rect, app: &TuiApp, overlay: &Overlay) {
    match overlay {
        Overlay::Context(state) => draw_context_picker(frame, area, app, state),
        Overlay::Namespace(state) => draw_namespace_picker(frame, area, app, state),
        Overlay::Container {
            pod_name,
            containers,
            state,
            purpose,
        } => {
            let title = match purpose {
                crate::app::ContainerPickerPurpose::Logs => " Select container (logs) ",
                crate::app::ContainerPickerPurpose::ExternalLogs => {
                    " Select container (logs → new terminal) "
                }
                crate::app::ContainerPickerPurpose::Exec => " Select container (exec) ",
            };
            draw_container_picker(frame, area, pod_name, containers, state, title)
        }
        Overlay::Confirm { title, detail, .. } => draw_simple_popup(
            frame,
            area,
            title,
            detail,
            "Enter confirm · Esc cancel",
            app,
        ),
        Overlay::Input {
            prompt,
            value,
            cursor,
            ..
        } => {
            let split = value
                .char_indices()
                .nth(*cursor)
                .map(|(i, _)| i)
                .unwrap_or(value.len());
            let (left, right) = value.split_at(split);
            let body = format!("{prompt}\n\n> {left}_{right}");
            draw_simple_popup(
                frame,
                area,
                " Input ",
                &body,
                "Enter confirm · Esc cancel",
                app,
            )
        }
        Overlay::ActionMenu {
            items,
            selected,
            filter,
        } => draw_action_menu(frame, area, app, items, *selected, filter),
        Overlay::Favorites(state) => draw_favorites_picker(frame, area, app, state),
        Overlay::EditorPicker(state) => draw_editor_picker(frame, area, app, state),
        Overlay::PortForwardList { selected } => {
            draw_port_forward_list(frame, area, app, *selected)
        }
        Overlay::Settings {
            cursor,
            path_selected,
        } => draw_settings(frame, area, app, *cursor, *path_selected),
        Overlay::Help => draw_help(frame, area, app),
    }
}

pub(super) fn draw_simple_popup(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    body: &str,
    hint: &str,
    app: &TuiApp,
) {
    let c = colors(app);
    let popup = centered_rect(60, 40, area);
    frame.render_widget(Clear, popup);
    let lines: Vec<Line> = body.lines().map(|l| Line::from(l.to_string())).collect();
    let mut content = lines;
    content.push(Line::from(""));
    content.push(Line::from(Span::styled(hint, Style::default().fg(c.muted))));
    frame.render_widget(
        Paragraph::new(content).block(
            Block::default()
                .borders(Borders::ALL)
                .title(title.to_string())
                .border_style(Style::default().fg(c.accent)),
        ),
        popup,
    );
}

pub(super) fn draw_action_menu(
    frame: &mut Frame,
    area: Rect,
    app: &TuiApp,
    items: &[crate::actions::ActionItem],
    selected: usize,
    filter: &str,
) {
    let c = colors(app);
    let filtered: Vec<(usize, &crate::actions::ActionItem)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            filter.is_empty() || item.label.to_lowercase().contains(&filter.to_lowercase())
        })
        .collect();
    let lines: Vec<PickerLine> = filtered
        .iter()
        .map(|(idx, item)| PickerLine {
            label: format!(" {} ", item.label),
            style: if *idx == selected {
                Style::default().fg(c.accent)
            } else {
                Style::default().fg(c.text)
            },
            selected: *idx == selected,
        })
        .collect();
    draw_searchable_popup(
        frame,
        area,
        " Actions ",
        filter,
        &lines,
        "Filter actions — Enter run · Esc cancel",
        if lines.is_empty() {
            "No matching actions"
        } else {
            ""
        },
    );
}

pub(super) fn draw_favorites_picker(
    frame: &mut Frame,
    area: Rect,
    app: &TuiApp,
    state: &crate::app::ListPickerState,
) {
    let c = colors(app);
    let indices = app.picker_indices();
    let list_height = centered_rect(70, 70, area).height.saturating_sub(6) as usize;
    let lines = build_picker_lines_from_strings(
        &indices,
        state.selected,
        list_height,
        |idx| {
            let f = &app.favorites[idx];
            format!("{}/{}/{}", f.kind, f.namespace, f.name)
        },
        |name| (name.to_string(), Style::default().fg(c.text)),
    );
    draw_searchable_popup(
        frame,
        area,
        " Favorites ",
        &state.search,
        &lines,
        "Jump to favorite resource",
        if indices.is_empty() {
            "No matching favorites"
        } else {
            ""
        },
    );
}

pub(super) fn draw_editor_picker(
    frame: &mut Frame,
    area: Rect,
    app: &TuiApp,
    state: &crate::app::ListPickerState,
) {
    let c = colors(app);
    let indices = app.picker_indices();
    let list_height = centered_rect(70, 70, area).height.saturating_sub(6) as usize;
    let lines = build_picker_lines_from_strings(
        &indices,
        state.selected,
        list_height,
        |idx| {
            let cand = &app.editor_candidates[idx];
            let status = if crate::app::editor_installed(cand.binary) {
                "installed"
            } else {
                "not installed"
            };
            format!("{} — {}", cand.label, status)
        },
        |name| {
            let installed = !name.contains("not installed");
            let style = if installed {
                Style::default().fg(c.text)
            } else {
                Style::default().fg(c.muted).add_modifier(Modifier::DIM)
            };
            (name.to_string(), style)
        },
    );
    draw_searchable_popup(
        frame,
        area,
        " Choose editor ",
        &state.search,
        &lines,
        "First run — pick an editor for apply/edit YAML. Installed ones shown brighter.",
        if indices.is_empty() {
            "No matching editors"
        } else {
            ""
        },
    );
}

pub(super) fn draw_port_forward_list(frame: &mut Frame, area: Rect, app: &TuiApp, selected: usize) {
    let c = colors(app);
    let lines: Vec<Line> = if app.port_forward_entries.is_empty() {
        vec![Line::from(Span::styled(
            "No active port-forwards",
            Style::default().fg(c.muted),
        ))]
    } else {
        app.port_forward_entries
            .iter()
            .enumerate()
            .map(|(idx, e)| {
                let style = if idx == selected {
                    Style::default()
                        .fg(c.accent)
                        .add_modifier(Modifier::REVERSED)
                } else {
                    Style::default().fg(c.text)
                };
                Line::from(Span::styled(
                    format!(
                        " {}  127.0.0.1:{} → :{} ",
                        e.label, e.local_port, e.remote_port
                    ),
                    style,
                ))
            })
            .collect()
    };
    draw_simple_popup(
        frame,
        area,
        " Port-forwards ",
        &lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "Enter stop · Esc close",
        app,
    );
}

pub(super) fn draw_settings(
    frame: &mut Frame,
    area: Rect,
    app: &TuiApp,
    cursor: SettingsCursor,
    path_selected: usize,
) {
    let c = colors(app);
    let rows = [
        (
            SettingsCursor::NativePortForward,
            format!(
                "Native port-forward: {}",
                if app.use_native_port_forward {
                    "on"
                } else {
                    "off"
                }
            ),
        ),
        (
            SettingsCursor::ExternalLogs,
            format!(
                "Logs in external terminal: {}",
                if app.external_logs { "on" } else { "off" }
            ),
        ),
        (
            SettingsCursor::Theme,
            format!("Theme: {}", app.theme_mode.as_str()),
        ),
        (
            SettingsCursor::AddKubeconfigPath,
            "Add extra kubeconfig path…".into(),
        ),
        (
            SettingsCursor::ExtraKubeconfigList,
            if app.extra_kubeconfig_paths.is_empty() {
                "Extra kubeconfigs: (none)".into()
            } else {
                format!(
                    "Extra kubeconfigs (d delete): {}",
                    app.extra_kubeconfig_paths
                        .get(path_selected)
                        .cloned()
                        .unwrap_or_default()
                )
            },
        ),
        (
            SettingsCursor::Editor,
            format!(
                "Editor: {}",
                app.editor.as_deref().unwrap_or("$VISUAL/$EDITOR/vi")
            ),
        ),
    ];
    let body = rows
        .iter()
        .map(|(key, label)| {
            let mark = if *key == cursor { ">" } else { " " };
            format!("{mark} {label}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let _ = c;
    draw_simple_popup(
        frame,
        area,
        " Settings ",
        &body,
        "Enter toggle/add · Esc close",
        app,
    );
}

pub(super) fn draw_help(frame: &mut Frame, area: Rect, app: &TuiApp) {
    let body = "\
Navigation: h/l focus · j/k move · Tab kind · c context · n namespace
Resources: d detail · 1/2/3 Describe/Events/Metrics · drag anywhere to copy · L or Ctrl+L logs
Search: / table filter · detail focus+/ or Ctrl+f find · n/N next/prev match · y copy name
Logs: click focus · y/Ctrl+C copy · right-click/double-click copy line · f follow
Detail pan: Shift/Alt/Ctrl+wheel or wheel on ←→ bar · ←/→ or </> · title shows col
Ops: m actions · Ctrl+d delete · s scale · R restart · a apply · E edit
Shell/PF: e exec (this terminal) · p port-forward · P list PF
Favorites: f toggle · F jump · o overview
Clusters: [ ] cycle tabs · Ctrl+t add · Ctrl+w close
UI: t theme · z zoom focused pane · , settings · ? help · q quit (Ctrl+C quits outside logs)";
    draw_simple_popup(frame, area, " Help ", body, "Esc/Enter close", app);
}

pub(super) fn draw_context_picker(
    frame: &mut Frame,
    area: Rect,
    app: &TuiApp,
    state: &crate::app::ListPickerState,
) {
    let active_context = if app.active_context.is_empty() {
        None
    } else {
        Some(app.active_context.as_str())
    };
    let indices = app.picker_indices();
    let list_height = centered_rect(70, 70, area).height.saturating_sub(6) as usize;

    let lines = build_picker_lines(
        app,
        &indices,
        state.selected,
        list_height,
        |app, idx| app.contexts[idx].as_str(),
        |name| {
            let usable = context_is_usable(name);
            let active = active_context == Some(name);
            let mut label = name.to_string();
            if active {
                label.push_str(" (current)");
            }
            if !usable {
                label.push_str(" (broken)");
            }
            let style = if active && usable {
                Style::default().fg(ACCENT)
            } else if usable {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(ERROR).add_modifier(Modifier::DIM)
            };
            (label, style)
        },
    );

    draw_searchable_popup(
        frame,
        area,
        " Switch context ",
        &state.search,
        &lines,
        "Contexts from kubeconfig — broken entries reference a missing cluster or user",
        if indices.is_empty() {
            "No matching contexts"
        } else {
            ""
        },
    );
}

pub(super) fn draw_namespace_picker(
    frame: &mut Frame,
    area: Rect,
    app: &TuiApp,
    state: &crate::app::ListPickerState,
) {
    let active_namespace = if app.active_namespace.is_empty() {
        None
    } else {
        Some(app.active_namespace.as_str())
    };
    let indices = app.picker_indices();
    let list_height = centered_rect(70, 70, area).height.saturating_sub(6) as usize;

    let lines = build_picker_lines(
        app,
        &indices,
        state.selected,
        list_height,
        |app, idx| app.namespaces[idx].as_str(),
        |name| {
            let active = active_namespace == Some(name);
            let label = if active {
                format!("{name} (current)")
            } else {
                name.to_string()
            };
            let style = if active {
                Style::default().fg(ACCENT)
            } else {
                Style::default().fg(Color::White)
            };
            (label, style)
        },
    );

    draw_searchable_popup(
        frame,
        area,
        " Switch namespace ",
        &state.search,
        &lines,
        "Namespaces in the current cluster",
        if indices.is_empty() {
            "No matching namespaces"
        } else {
            ""
        },
    );
}

pub(super) fn draw_container_picker(
    frame: &mut Frame,
    area: Rect,
    pod_name: &str,
    containers: &[String],
    state: &crate::app::ListPickerState,
    title: &str,
) {
    let indices: Vec<usize> = {
        let query = state.search.to_lowercase();
        containers
            .iter()
            .enumerate()
            .filter(|(_, name)| query.is_empty() || name.to_lowercase().contains(&query))
            .map(|(idx, _)| idx)
            .collect()
    };
    let list_height = centered_rect(70, 70, area).height.saturating_sub(6) as usize;

    let lines = build_picker_lines_from_strings(
        &indices,
        state.selected,
        list_height,
        |idx| containers[idx].clone(),
        |name| (name.to_string(), Style::default().fg(Color::White)),
    );

    draw_searchable_popup(
        frame,
        area,
        title,
        &state.search,
        &lines,
        &format!("Pod: {pod_name}"),
        if indices.is_empty() {
            "No matching containers"
        } else {
            ""
        },
    );
}

struct PickerLine {
    label: String,
    style: Style,
    selected: bool,
}

fn build_picker_lines(
    app: &TuiApp,
    indices: &[usize],
    selected: usize,
    list_height: usize,
    name_at: impl Fn(&TuiApp, usize) -> &str,
    decorate: impl Fn(&str) -> (String, Style),
) -> Vec<PickerLine> {
    let scroll = selected.saturating_sub(list_height.saturating_sub(1));
    let mut lines = Vec::new();

    for (idx, &item_idx) in indices.iter().enumerate().skip(scroll) {
        if lines.len() >= list_height {
            break;
        }
        let name = name_at(app, item_idx);
        let (label, style) = decorate(name);
        lines.push(PickerLine {
            label,
            style,
            selected: idx == selected,
        });
    }

    lines
}

fn build_picker_lines_from_strings(
    indices: &[usize],
    selected: usize,
    list_height: usize,
    name_at: impl Fn(usize) -> String,
    decorate: impl Fn(&str) -> (String, Style),
) -> Vec<PickerLine> {
    let scroll = selected.saturating_sub(list_height.saturating_sub(1));
    let mut lines = Vec::new();

    for (idx, &item_idx) in indices.iter().enumerate().skip(scroll) {
        if lines.len() >= list_height {
            break;
        }
        let name = name_at(item_idx);
        let (label, style) = decorate(&name);
        lines.push(PickerLine {
            label,
            style,
            selected: idx == selected,
        });
    }

    lines
}

fn draw_searchable_popup(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    search: &str,
    lines: &[PickerLine],
    hint: &str,
    empty_message: &str,
) {
    let popup = centered_rect(70, 70, area);
    frame.render_widget(Clear, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(popup);

    let filter = Paragraph::new(Line::from(vec![
        Span::styled("Filter: ", Style::default().fg(MUTED)),
        Span::styled(
            if search.is_empty() {
                "_".to_string()
            } else {
                search.to_string()
            },
            Style::default().fg(Color::White),
        ),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(title)
            .border_style(Style::default().fg(ACCENT)),
    );
    frame.render_widget(filter, chunks[0]);

    let rendered = if !empty_message.is_empty() {
        vec![Line::from(Span::styled(
            empty_message,
            Style::default().fg(MUTED),
        ))]
    } else {
        lines
            .iter()
            .map(|line| {
                let marker = if line.selected { "▸ " } else { "  " };
                let style = if line.selected {
                    line.style.add_modifier(Modifier::REVERSED)
                } else {
                    line.style
                };
                Line::from(Span::styled(format!("{marker}{}", line.label), style))
            })
            .collect()
    };

    let list = Paragraph::new(rendered).block(
        Block::default()
            .borders(Borders::LEFT | Borders::RIGHT)
            .border_style(Style::default().fg(ACCENT)),
    );
    frame.render_widget(list, chunks[1]);

    let footer = Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(MUTED)))).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(ACCENT)),
    );
    frame.render_widget(footer, chunks[2]);
}
