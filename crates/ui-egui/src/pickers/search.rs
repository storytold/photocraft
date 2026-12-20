//! Shared picker search state access, query matching and search-row presentation.

use std::collections::{BTreeMap, BTreeSet};

use crate::pickers::browser::labels::{PickerAction, PickerAsset, label};
use crate::pickers::browser::projection::{GroupView, ItemView};
use crate::pickers::state::PresetUi;

/// Return the normalized query used by the shared browser for one picker panel.
pub(crate) fn query(state: &PresetUi, panel: &str) -> String {
    state.search.get(panel).map(|query| query.trim().to_lowercase()).unwrap_or_default()
}

/// Draw the standard search row for panels that expose the common search control.
pub(crate) fn show_search_bar(ui: &mut egui::Ui, state: &mut PresetUi, panel: &str) {
    if crate::pickers::kind::PickerKind::from_panel(panel).is_some_and(crate::pickers::kind::PickerKind::has_search_and_recents)
        && state.search_visible.get(panel).copied().unwrap_or(true)
    {
        let query = state.search.entry(panel.to_owned()).or_default();
        let tokens = crate::theme::Tokens::get(ui.ctx());
        let Some(kind) = crate::pickers::kind::PickerKind::from_panel(panel) else { return };
        let asset = PickerAsset::from_kind(kind);
        let hint = label(PickerAction::Search, asset);
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            crate::pickers::ui_helpers::paint_icon(ui, icon_rect, "search", tokens.text_faint);
            let search_id = search_widget_id(ui, panel);
            let focused = ui.memory(|memory| memory.has_focus(search_id));
            let hint_color = tokens.text_faint.linear_multiply(hint_opacity(focused, query.is_empty()));
            let original_style = ui.style().clone();
            let mut style = (**ui.style()).clone();
            style.visuals.weak_text_color = Some(hint_color);
            ui.set_style(style);
            let response = ui.add(
                egui::TextEdit::singleline(query).id(search_id).desired_width(ui.available_width()).hint_text(egui::RichText::new(hint.as_ref()).italics()),
            );
            ui.set_style((*original_style).clone());
            if response.has_focus() {
                ui.painter().rect_stroke(response.rect, tokens.radius_sm, egui::Stroke::new(1.0, tokens.accent_border), egui::StrokeKind::Inside);
            }
        });
    }
}

fn search_widget_id(ui: &egui::Ui, panel: &str) -> egui::Id {
    egui::Id::unique(("picker-search", panel, ui.layer_id()))
}

fn hint_opacity(focused: bool, empty: bool) -> f32 {
    if focused && empty { 0.35 } else { 0.65 }
}

pub(crate) fn group_matches_query(group: &GroupView, query: &str) -> bool {
    !query.is_empty() && (group.name.to_lowercase().contains(query) || group.display_label().to_lowercase().contains(query))
}

pub(crate) fn item_matches_query(item: &ItemView, query: &str) -> bool {
    !query.is_empty() && (item.name.to_lowercase().contains(query) || item.group_path.iter().any(|part| part.to_lowercase().contains(query)))
}

/// Include ancestors of matching groups so search results retain their full hierarchy.
/// Ancestor inclusion affects headers only; card matching remains independently filtered.
pub(crate) fn groups_visible_for_query(groups: &[GroupView], parents: &BTreeMap<String, String>, query: &str) -> BTreeSet<String> {
    let mut visible = BTreeSet::new();
    if query.is_empty() {
        return groups.iter().map(|group| group.name.clone()).collect();
    }

    for group in groups {
        if !group_matches_query(group, query) && !group.items.iter().any(|item| item_matches_query(item, query)) {
            continue;
        }
        let mut current = Some(group.name.as_str());
        while let Some(name) = current {
            if !visible.insert(name.to_owned()) {
                break;
            }
            current = parents.get(name).map(String::as_str);
        }
    }
    visible
}

pub(crate) fn item_visible_for_query(item: &ItemView, query: &str, group_matches: bool) -> bool {
    query.is_empty() || group_matches || item_matches_query(item, query)
}

#[cfg(all(test, feature = "picker-tests-legacy"))]
mod tests {
    use std::collections::BTreeMap;

    use super::{groups_visible_for_query, show_search_bar};
    use crate::pickers::browser::projection::{GroupView, ItemView};
    use crate::pickers::state::PresetUi;
    use egui::{Color32, Shape, vec2};
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn search_placeholder_is_dimmer_only_while_focused_and_empty() {
        fn placeholder_color(output: &egui::FullOutput) -> Color32 {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    Shape::Text(text) if text.galley.job.text == "Search Gradients" => text.galley.job.sections.first().map(|section| section.format.color),
                    _ => None,
                })
                .expect("search placeholder is painted")
        }

        let mut harness = Harness::builder()
            .with_size(vec2(420.0, 100.0))
            .build_ui_state(|ui, state: &mut PresetUi| show_search_bar(ui, state, "gradients"), PresetUi::default());
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        harness.run_steps(3);
        let unfocused_alpha = placeholder_color(harness.output()).a();

        harness.get_by_role(egui::accesskit::Role::TextInput).click();
        harness.run_steps(3);
        assert!(harness.get_by_role(egui::accesskit::Role::TextInput).is_focused(), "the search field received focus");
        let focused_alpha = placeholder_color(harness.output()).a();

        assert!(focused_alpha < unfocused_alpha, "focused placeholder alpha {focused_alpha} should be below unfocused alpha {unfocused_alpha}");
        assert_eq!(super::hint_opacity(false, true), 0.65);
        assert_eq!(super::hint_opacity(true, false), 0.65);
    }

    #[test]
    fn simultaneous_picker_surfaces_have_distinct_search_widget_ids() {
        use egui::{Area, Id, Order, pos2};

        let mut harness = Harness::builder().with_size(vec2(640.0, 360.0)).build_ui_state(
            |ui, state: &mut PresetUi| {
                let docked_id = super::search_widget_id(ui, "brushes");
                Area::new(Id::unique("brush-picker-search-test")).order(Order::Foreground).fixed_pos(pos2(40.0, 140.0)).show(ui.ctx(), |popup_ui| {
                    let popup_id = super::search_widget_id(popup_ui, "brushes");
                    assert_ne!(docked_id, popup_id, "the floating panel and right-click picker need independent widget identities");
                    super::show_search_bar(popup_ui, state, "brushes");
                });
                super::show_search_bar(ui, state, "brushes");
            },
            PresetUi::default(),
        );
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::AppTheme::pro_medium());
        harness.run_steps(3);
    }

    #[test]
    fn matching_child_group_keeps_its_complete_parent_hierarchy_visible() {
        let groups = vec![
            GroupView {
                label: String::new(),
                name: "Group A".into(),
                root_only: false,
                items: vec![ItemView { key: "parent-card".into(), name: "Parent card".into(), group_path: Vec::new() }],
            },
            GroupView {
                label: String::new(),
                name: "Group B".into(),
                root_only: false,
                items: vec![ItemView { key: "child-card".into(), name: "Child card".into(), group_path: Vec::new() }],
            },
            GroupView {
                label: String::new(),
                name: "Unrelated".into(),
                root_only: false,
                items: vec![ItemView { key: "other-card".into(), name: "Other card".into(), group_path: Vec::new() }],
            },
        ];
        let parents = BTreeMap::from([("Group B".into(), "Group A".into())]);
        assert_eq!(groups_visible_for_query(&groups, &parents, "group b"), ["Group A".to_owned(), "Group B".to_owned()].into());
    }

    #[test]
    fn matching_group_item_also_keeps_all_ancestors_visible() {
        let groups = vec![
            GroupView { label: String::new(), name: "Root".into(), root_only: false, items: Vec::new() },
            GroupView { label: String::new(), name: "Child".into(), root_only: false, items: Vec::new() },
            GroupView {
                label: String::new(),
                name: "Grandchild".into(),
                root_only: false,
                items: vec![ItemView { key: "target".into(), name: "Target asset".into(), group_path: Vec::new() }],
            },
        ];
        let parents = BTreeMap::from([("Child".into(), "Root".into()), ("Grandchild".into(), "Child".into())]);
        assert_eq!(groups_visible_for_query(&groups, &parents, "target"), ["Root".to_owned(), "Child".to_owned(), "Grandchild".to_owned()].into());
    }
}
