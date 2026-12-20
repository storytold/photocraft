use super::super::{BrowserAdapter, BrowserCapabilities, BrowserOptions, ItemPaintState, browser};
use super::{group, item, test_last_group_headers};
use crate::pickers::state::PresetUi;
use egui_kittest::{Harness, kittest::Queryable};

fn nested_group_drop_harness(target_nested_card: bool) -> Harness<'static, PresetUi> {
    let groups = vec![group("A", vec![item("nested-card", "Nested item", &["Nested"])]), group("B", vec![item("root-card", "Root item", &[])])];
    let mut initial_state = PresetUi::default();
    initial_state
        .layout
        .expanded_groups
        .extend(groups.iter().map(|group| format!("hierarchy-drop-test/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    let mut h = Harness::builder().with_size(egui::vec2(420.0, 360.0)).build_ui_state(
        move |ui, state: &mut PresetUi| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let mut paint_item = |_: &egui::Ui, _: egui::Rect, _: usize, _: usize, _: ItemPaintState| {};
            let mut adapter = BrowserAdapter {
                panel: "hierarchy-drop-test",
                groups: &groups,
                projection_keys: None,
                options: BrowserOptions { canvas: egui::Rect::NOTHING, flush: false, center_grid: false, compact_context_menus: false, root_item_group: None },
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
                #[cfg(all(test, feature = "picker-tests"))]
                test_move_observer: None,
                hierarchy_item_move: None,
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            let _ = browser(ui, state, &mut adapter, 300.0);
        },
        initial_state,
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro_medium());
    h.run_steps(3);

    let source = test_last_group_headers(&h.ctx, "hierarchy-drop-test").into_iter().find(|(name, _)| name == "B").map(|(_, rect)| rect.center()).unwrap();
    let target = if target_nested_card { h.get_by_label("Nested item").rect().center() } else { h.get_by_label("Nested").rect().center() };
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
fn layout_hierarchy_rejects_root_group_drops_into_path_aware_nested_targets() {
    for nested_card in [false, true] {
        let h = nested_group_drop_harness(nested_card);
        assert_eq!(h.state().layout.parent_of("hierarchy-drop-test", "B"), None);
        assert!(
            !h.state().layout.hierarchy_order.get("hierarchy-drop-test").is_some_and(|orders| orders.contains_key("")),
            "an unsupported path-aware destination must not mutate root ordering"
        );
    }
}
