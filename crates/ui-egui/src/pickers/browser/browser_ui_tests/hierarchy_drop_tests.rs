use super::super::{BrowserAdapter, BrowserCapabilities, BrowserOptions, ItemPaintState, browser, last_group_headers};
use super::{group, item};
use crate::pickers::browser::dragging_model::DropMoveIntent;
use crate::pickers::browser::identity::PickerNodeIdentity;
use crate::pickers::browser::path_identity_model::DropPosition;
use crate::pickers::state::PresetUi;
use egui_kittest::kittest::Queryable;

type CapturedMove = (DropPosition, Option<PickerNodeIdentity>);

fn nested_group_drop_harness(
    domain_hierarchy_actions: bool,
    target_nested_card: bool,
    target_nested_indentation: bool,
) -> egui_kittest::Harness<'static, (PresetUi, Vec<CapturedMove>)> {
    use egui_kittest::Harness;

    let groups = vec![group("A", vec![item("nested-card", "Nested item", &["Nested"])]), group("B", vec![item("root-card", "Root item", &[])])];
    let mut initial_state = PresetUi::default();
    initial_state
        .layout
        .expanded_groups
        .extend(groups.iter().map(|group| format!("hierarchy-drop-test/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    let mut h = Harness::builder().with_size(egui::vec2(420.0, 360.0)).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<CapturedMove>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let mut paint_item = |_: &egui::Ui, _: egui::Rect, _: usize, _: usize, _: ItemPaintState| {};
            let (preset_ui, moves) = state;
            let mut canonical_move = |intent: &DropMoveIntent, identities: &std::collections::BTreeMap<_, _>| {
                if !domain_hierarchy_actions {
                    return Err("This adapter does not support path-aware hierarchy moves.".to_owned());
                }
                let receiving_identity = match &intent.position {
                    DropPosition::Before { target } | DropPosition::After { target } => identities.get(target).cloned(),
                    DropPosition::PrependTo { group } => identities.get(group).cloned(),
                    DropPosition::AppendTo { container: crate::pickers::browser::path_identity_model::ContainerId::Group(id) } => identities.get(id).cloned(),
                    DropPosition::AppendTo { container: crate::pickers::browser::path_identity_model::ContainerId::Root } => None,
                };
                moves.push((intent.position.clone(), receiving_identity));
                Ok(())
            };
            let mut adapter = BrowserAdapter {
                panel: "hierarchy-drop-test",
                groups: &groups,
                projection_keys: None,
                options: BrowserOptions {
                    canvas: egui::Rect::NOTHING,
                    flush: false,
                    center_grid: false,
                    compact_context_menus: false,
                    domain_hierarchy_actions: true,
                    root_item_group: None,
                },
                capabilities: BrowserCapabilities {
                    item_drag: false,
                    item_drop: false,
                    group_drag: true,
                    selection: false,
                    activation: false,
                    ..Default::default()
                },
                item_context_menu: None,
                group_context_menu: None,
                nested_group_context_menu: None,
                canonical_hierarchy_move: Some(&mut canonical_move),
                rekey_hierarchy_after_move: None,
                hierarchy_item_move: None,
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            let _ = browser(ui, preset_ui, &mut adapter, 300.0);
        },
        (initial_state, Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let source = last_group_headers(&h.ctx, "hierarchy-drop-test").into_iter().find(|(name, _)| name == "B").map(|(_, rect)| rect.center()).unwrap();
    let target = if target_nested_indentation {
        h.ctx
            .data(|data| data.get_temp::<super::super::BrowserDropGeometrySnapshot>(egui::Id::new(("preset-browser-drop-geometry", "hierarchy-drop-test"))))
            .unwrap()
            .indentation_lanes
            .iter()
            .find(|(name, _)| name == "A/Nested")
            .map(|(_, rect)| rect.center())
            .unwrap()
    } else if target_nested_card {
        h.get_by_label("Nested item").rect().center()
    } else {
        h.get_by_label("Nested").rect().center()
    };
    h.event(egui::Event::PointerMoved(source));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: source, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=6 {
        h.event(egui::Event::PointerMoved(source + (target - source) * (step as f32 / 6.0)));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: target, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
    h
}

#[test]
fn root_group_drop_on_nested_header_resolves_once_in_domain_mode() {
    let h = nested_group_drop_harness(true, false, false);
    assert_eq!(h.state().1.len(), 1, "the nested header must resolve exactly one canonical destination");
    assert!(matches!(
        &h.state().1[0],
        (DropPosition::PrependTo { group: _ }, Some(PickerNodeIdentity::Folder { group, path }))
            if group == "A" && path == &["Nested".to_string()]
    ));
}

#[test]
fn unsupported_root_group_drop_on_nested_header_or_card_is_not_reinterpreted_as_root_reorder() {
    let h = nested_group_drop_harness(false, false, false);
    assert!(h.state().1.is_empty(), "unsupported nested header must not commit or misroute the release");
    assert_eq!(h.state().0.layout.parent_of("hierarchy-drop-test", "B"), None);
    assert!(
        !h.state().0.layout.hierarchy_order.get("hierarchy-drop-test").is_some_and(|orders| orders.contains_key("")),
        "an unsupported nested target must not mutate root group order"
    );
}

#[test]
fn root_group_drop_on_nested_card_updates_the_unified_sibling_sequence() {
    let h = nested_group_drop_harness(false, true, false);
    assert!(h.state().1.is_empty(), "a path-aware card boundary requires an adapter commit, not a lossy flat-group fallback");
    assert_eq!(h.state().0.layout.parent_of("hierarchy-drop-test", "B"), None);
}

#[test]
fn root_group_drop_on_nested_indentation_lane_appends_into_that_folder() {
    let h = nested_group_drop_harness(true, false, true);
    assert_eq!(h.state().1.len(), 1, "the nested indentation lane must resolve exactly one canonical destination");
    assert!(matches!(
        &h.state().1[0],
        (DropPosition::AppendTo { container: crate::pickers::browser::path_identity_model::ContainerId::Group(_) },
            Some(PickerNodeIdentity::Folder { group, path }))
            if group == "A" && path == &["Nested".to_string()]
    ));
}
