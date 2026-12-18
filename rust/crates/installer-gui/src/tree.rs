//! Дерево облачных папок с трёхсостоя́чными чекбоксами.

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui;

#[derive(Clone, Default)]
pub struct Node {
    pub name: String,
    pub path: String,
    pub children: BTreeMap<String, Node>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tri {
    None,
    Some,
    All,
}

/// Строит дерево из плоского списка путей вида `A/B/C`.
pub fn build_tree(paths: &[String]) -> Node {
    let mut root = Node::default();
    for raw in paths {
        let path = raw.trim().trim_matches('/');
        if path.is_empty() {
            continue;
        }
        let mut node = &mut root;
        let mut acc = String::new();
        for part in path.split('/') {
            acc = if acc.is_empty() {
                part.to_string()
            } else {
                format!("{acc}/{part}")
            };
            node = node
                .children
                .entry(part.to_string())
                .or_insert_with(|| Node {
                    name: part.to_string(),
                    path: acc.clone(),
                    children: BTreeMap::new(),
                });
        }
    }
    root
}

pub fn state_for(selected: &BTreeSet<String>, path: &str) -> Tri {
    if selected.contains(path) {
        return Tri::All;
    }
    let prefix = format!("{path}/");
    if selected.iter().any(|item| item.starts_with(&prefix)) {
        return Tri::Some;
    }
    if selected
        .iter()
        .any(|item| path.starts_with(&format!("{item}/")))
    {
        return Tri::All;
    }
    Tri::None
}

pub fn is_selected(selected: &BTreeSet<String>, path: &str) -> bool {
    state_for(selected, path) == Tri::All
}

pub fn toggle(selected: &mut BTreeSet<String>, path: &str, checked: bool) {
    if checked {
        // Если родитель уже выбран, дочерний путь неявно выбран — не дублируем.
        if selected
            .iter()
            .any(|item| path.starts_with(&format!("{item}/")))
        {
            return;
        }
        selected.insert(path.to_string());
    } else {
        selected.remove(path);
    }
    let prefix = format!("{path}/");
    selected.retain(|item| !item.starts_with(&prefix));
}

pub fn select_all(selected: &mut BTreeSet<String>, tree: &Node) {
    selected.clear();
    for child in tree.children.values() {
        selected.insert(child.path.clone());
    }
}

/// Все известные пути, выбранные явно или через родителя.
pub fn selected_paths(tree: &Node, selected: &BTreeSet<String>) -> Vec<String> {
    fn walk(node: &Node, selected: &BTreeSet<String>, out: &mut Vec<String>) {
        for child in node.children.values() {
            if is_selected(selected, &child.path) {
                out.push(child.path.clone());
            }
            walk(child, selected, out);
        }
    }
    let mut out = Vec::new();
    walk(tree, selected, &mut out);
    out
}

fn tri_checkbox(ui: &mut egui::Ui, state: Tri, enabled: bool) -> egui::Response {
    let mut checked = state == Tri::All;
    let response = ui.add_enabled(
        enabled,
        egui::Checkbox::without_text(&mut checked).indeterminate(state == Tri::Some),
    );
    response
}

/// Дерево с ленивой загрузкой: «+» у папки без известных детей запрашивает
/// загрузку её непосредственных подпапок (возвращает путь для запроса).
pub fn show_tree_lazy(
    ui: &mut egui::Ui,
    node: &Node,
    depth: usize,
    selected: &mut BTreeSet<String>,
    expanded: &mut BTreeSet<String>,
    loaded: &BTreeSet<String>,
    loading: Option<&str>,
) -> Option<String> {
    let mut request = None;
    for child in node.children.values() {
        let has_children = !child.children.is_empty();
        let is_expanded = expanded.contains(&child.path);
        let is_loading = loading == Some(child.path.as_str());
        let can_expand = has_children || !loaded.contains(&child.path);
        let state = state_for(selected, &child.path);
        let implicit = state == Tri::All && !selected.contains(&child.path);

        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 14.0);
            if is_loading {
                ui.add(egui::Spinner::new().size(14.0));
            } else if can_expand {
                let arrow = if is_expanded { "-" } else { "+" };
                if ui
                    .add(
                        egui::Button::new(arrow)
                            .frame(false)
                            .min_size(egui::vec2(16.0, 16.0)),
                    )
                    .clicked()
                {
                    if is_expanded {
                        expanded.remove(&child.path);
                    } else if has_children {
                        expanded.insert(child.path.clone());
                    } else if !loaded.contains(&child.path) {
                        request = Some(child.path.clone());
                    }
                }
            } else {
                ui.add_space(18.0);
            }
            let response = tri_checkbox(ui, state, !implicit);
            if response.clicked() {
                toggle(selected, &child.path, state != Tri::All);
            }
            ui.label(&child.name);
        });

        if is_expanded && has_children {
            if let Some(req) =
                show_tree_lazy(ui, child, depth + 1, selected, expanded, loaded, loading)
            {
                if request.is_none() {
                    request = Some(req);
                }
            }
        }
    }
    request
}

pub fn show_flat(
    ui: &mut egui::Ui,
    paths: &[String],
    selected: &mut BTreeSet<String>,
    limit: usize,
) {
    let mut shown = 0usize;
    for path in paths {
        if shown >= limit {
            ui.label(format!("… показаны первые {limit}"));
            break;
        }
        shown += 1;
        let state = state_for(selected, path);
        let implicit = state == Tri::All && !selected.contains(path);
        ui.horizontal(|ui| {
            let response = tri_checkbox(ui, state, !implicit);
            if response.clicked() {
                toggle(selected, path, state != Tri::All);
            }
            ui.label(path);
        });
    }
}
