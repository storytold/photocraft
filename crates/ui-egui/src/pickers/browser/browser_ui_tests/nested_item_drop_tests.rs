use super::*;

#[test]
fn actual_list_row_accepts_an_item_drop_from_a_different_group() {
    let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), PresetUi::default(), true);
    let source = h.get_by_label("B card 1").rect().center();
    let target_row = h.get_by_label("A card 2").rect();
    let target = pos2(target_row.center().x, target_row.center().y + 1.0);

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().2, [("B".into(), "b1".into(), "A".into(), 2)]);
}

#[test]
fn actual_list_item_drop_on_a_group_header_moves_it_into_that_group() {
    let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), PresetUi::default(), true);
    let source = h.get_by_label("A card 1").rect().center();
    let target = h.get_by_label("B").rect().center();

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().2, [("A".into(), "a1".into(), "B".into(), 0)]);
}

#[test]
fn actual_nested_list_item_drop_at_root_append_promotes_it_to_a_root_sibling() {
    let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a(), true);
    let source = h.get_by_label("B card 1").rect().center();
    let last_row = h.get_by_label("C card 1").rect();
    let target = pos2(last_row.center().x, last_row.bottom() + 8.0);

    pointer_drag(&mut h, source, target);

    let root_order = &h.state().0.layout.hierarchy_order[PANEL][""];
    assert!(root_order.contains(&HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() }), "root order: {root_order:?}");
    assert!(!h.state().0.layout.hierarchy_order[PANEL]["B"].contains(&HierarchyOrderEntry::Item("b1".into())));
}

#[test]
fn actual_card_drag_into_nested_group_uses_the_destination_groups_final_index() {
    for (after, expected_index) in [(false, 0), (true, 1)] {
        let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
        let source = h.get_by_label("A card 2").rect().center();
        let target_rect = h.get_by_label("B card 1").rect();
        let target = if after { pos2(target_rect.right() - 2.0, target_rect.center().y) } else { pos2(target_rect.left() + 2.0, target_rect.center().y) };
        pointer_drag(&mut h, source, target);
        assert_eq!(h.state().2, [("A".into(), "a2".into(), "B".into(), expected_index)]);
    }
}

#[test]
fn actual_nested_card_drag_back_to_its_parent_group_shows_the_drop_indicator() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let source = h.get_by_label("B card 1").rect().center();
    let target_row = h.get_by_label("A card 2").rect();
    let target = pos2(target_row.left() + 2.0, target_row.center().y);

    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent;
    let ppp = h.ctx.pixels_per_point();
    let image = h.render().expect("render nested-to-parent card drop preview");
    let x = (target_row.left() * ppp).round() as u32;
    let y = (target_row.center().y * ppp).round() as u32;
    assert!(
        (x.saturating_sub(2)..=(x + 2)).any(|px| px < image.width() && y < image.height() && image.get_pixel(px, y).0[..3] == accent.to_array()[..3]),
        "moving a nested card into its parent group should show the leading-edge insertion indicator"
    );

    h.event(Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert_eq!(h.state().2, [("B".into(), "b1".into(), "A".into(), 1)]);
}

#[test]
fn actual_root_card_is_rendered_between_root_groups_and_can_be_dropped_into_a_group() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_root_item_between_groups("A", "a1"));
    let a_header = h.get_by_label("A").rect();
    let root_card = h.get_by_label("A card 1").rect();
    let b_header = h.get_by_label("B").rect();
    assert_eq!(root_card.left(), a_header.left(), "root-level cards should share the root tree's one-pixel inset without an additional card indent");
    assert!(a_header.center().y < root_card.center().y && root_card.center().y < b_header.center().y);

    pointer_drag(&mut h, root_card.center(), b_header.center());
    assert_eq!(h.state().2, [("A".into(), "a1".into(), "B".into(), 0)]);
}

#[test]
fn actual_nested_card_drop_on_root_group_header_is_committed() {
    let mut h = harness(nested_group_tree(), vec2(520.0, 900.0));
    let source = h.get_by_label("A card 1").rect().center();
    let target = h.get_by_label("B").rect().center();

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().2, [("A".into(), "a1".into(), "B".into(), 0)]);
}

#[test]
fn actual_nested_card_drop_at_root_append_area_promotes_card_to_root_level() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let source = h.get_by_label("B card 1").rect().center();
    let last_card = h.get_by_label("C card 1").rect();
    // B is nested inside A; C is the final root sibling, so the root-end target follows C.
    let target = pos2(last_card.center().x, last_card.bottom() + 8.0);

    pointer_drag(&mut h, source, target);

    let root_order = &h.state().0.layout.hierarchy_order[PANEL][""];
    assert!(
        root_order.contains(&HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() }),
        "the nested card should be persisted in the root sibling sequence; root order: {root_order:?}"
    );
    assert!(!h.state().0.layout.hierarchy_order[PANEL]["B"].contains(&HierarchyOrderEntry::Item("b1".into())));
}
