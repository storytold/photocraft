use super::*;

fn pos2(x: f32, y: f32) -> Pos2 {
    Pos2::new(x, y)
}

fn nested_group_tree() -> Vec<GroupView> {
    vec![
        group("A", vec![item("a1", "A card 1", &[]), item("a2", "A card 2", &[]), item("a3", "A card 3", &[])]),
        group("B", vec![item("b1", "B card 1", &[]), item("b2", "B card 2", &[])]),
        group("C", vec![item("c1", "C card 1", &[])]),
    ]
}

fn with_b_nested_in_a() -> PresetUi {
    let mut state = PresetUi::default();
    state.layout.nest_group(PANEL, &["A".into(), "B".into(), "C".into()], "B", Some("A"));
    state.layout.set_hierarchy_order(
        PANEL,
        "A",
        vec![
            HierarchyOrderEntry::Group("B".into()),
            HierarchyOrderEntry::Item("a1".into()),
            HierarchyOrderEntry::Item("a2".into()),
            HierarchyOrderEntry::Item("a3".into()),
        ],
    );
    state
}

fn with_nested_item_before_group() -> PresetUi {
    let mut state = with_b_nested_in_a();
    state.layout.set_hierarchy_order(
        PANEL,
        "A",
        vec![
            HierarchyOrderEntry::Item("a1".into()),
            HierarchyOrderEntry::Group("B".into()),
            HierarchyOrderEntry::Item("a2".into()),
            HierarchyOrderEntry::Item("a3".into()),
        ],
    );
    state
}

fn with_root_item_between_groups(group: &str, key: &str) -> PresetUi {
    let mut state = PresetUi::default();
    state.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::RootItem { group: group.into(), key: key.into() },
            HierarchyOrderEntry::Group("B".into()),
        ],
    );
    state
}

fn with_root_item_before_group(group: &str, key: &str, lower_group: &str) -> PresetUi {
    let mut state = PresetUi::default();
    state.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![HierarchyOrderEntry::RootItem { group: group.into(), key: key.into() }, HierarchyOrderEntry::Group(lower_group.into())],
    );
    state
}

fn with_consecutive_root_cards_from_different_groups() -> PresetUi {
    let mut state = PresetUi::default();
    state.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
            HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() },
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::Group("B".into()),
            HierarchyOrderEntry::Group("C".into()),
        ],
    );
    state
}

fn pointer_drag<S>(h: &mut Harness<'static, S>, source: Pos2, target: Pos2) {
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

fn drag_labels(h: &mut Harness<'static, UiTestState>, source: &str, target: &str, offset: Vec2) {
    let from = h.get_by_label(source).rect().center();
    let to = h.get_by_label(target).rect().center() + offset;
    pointer_drag(h, from, to);
}

fn mixed_tree() -> Vec<GroupView> {
    vec![
        group("A", vec![item("a1", "A card 1", &[]), item("a2", "A card 2", &[]), item("a3", "A card 3", &[])]),
        group("B", vec![item("b1", "B card 1", &[]), item("b2", "B card 2", &[])]),
        group("C", vec![item("c1", "C card 1", &[])]),
    ]
}

#[path = "hierarchy_interaction_tests.rs"]
mod hierarchy_interaction_tests;

#[path = "layout_selection_tests.rs"]
mod layout_selection_tests;

#[path = "drag_selection_tests.rs"]
mod drag_selection_tests;

#[path = "drop_geometry_tests.rs"]
mod drop_geometry_tests;
