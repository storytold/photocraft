use super::*;

#[test]
fn actual_open_nonempty_group_header_body_drops_into_the_group() {
    for y in [-5.0, 0.0, 5.0] {
        let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
        drag_labels(&mut h, "C", "A", vec2(0.0, y));
        let children = &h.state().0.layout.hierarchy_order[PANEL]["A"];
        assert_eq!(children.first(), Some(&HierarchyOrderEntry::Group("C".into())), "header offset y={y}: {children:?}");
        assert_eq!(children.iter().filter(|entry| **entry == HierarchyOrderEntry::Group("C".into())).count(), 1);
        assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), Some("A"));
    }

    let y = 5.0;
    let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
    drag_labels(&mut h, "C", "A", vec2(0.0, y));
    let children = &h.state().0.layout.hierarchy_order[PANEL]["A"];
    assert_eq!(children.first(), Some(&HierarchyOrderEntry::Group("C".into())), "header offset y={y}: {children:?}");
    assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), Some("A"), "lower-half drop into an open non-empty group");
}

#[test]
fn actual_open_nested_nonempty_header_drops_into_the_group_across_its_full_height() {
    for y in [-8.0, 0.0] {
        let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
        drag_labels(&mut h, "C", "B", vec2(0.0, y));
        let b = &h.state().0.layout.hierarchy_order[PANEL]["B"];
        assert_eq!(b.first(), Some(&HierarchyOrderEntry::Group("C".into())), "nested header offset y={y}: {b:?}");
        assert_eq!(h.state().0.layout.parent_of(PANEL, "B"), Some("A"));
        assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), Some("B"));
    }

    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    drag_labels(&mut h, "C", "B", vec2(0.0, 8.0));
    let b = &h.state().0.layout.hierarchy_order[PANEL]["B"];
    assert_eq!(b.first(), Some(&HierarchyOrderEntry::Group("C".into())), "lower-half drop into open non-empty B: {b:?}");
    assert_eq!(h.state().0.layout.parent_of(PANEL, "B"), Some("A"));
    assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), Some("B"));
}

#[test]
fn actual_cards_and_headers_share_the_same_indent_at_every_hierarchy_depth() {
    let h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());

    let a_header = h.get_by_label("A").rect();
    let a_card = h.get_by_label("A card 1").rect();
    let b_header = h.get_by_label("B").rect();
    let b_card = h.get_by_label("B card 1").rect();

    assert_eq!(a_card.left() - a_header.left(), 20.0, "cards directly inside a root group should be indented one level beyond their group header");
    assert_eq!(b_card.left() - b_header.left(), 20.0, "cards inside a nested group should be indented one level beyond their nested group header");
    assert_eq!(b_header.left() - a_header.left(), 20.0, "each nested hierarchy level adds exactly twenty pixels");
    assert_eq!(b_card.left() - a_card.left(), 20.0, "cards should inherit the same twenty-pixel hierarchy step as headers");
}

#[test]
fn actual_card_edge_drop_reorders_mixed_siblings_at_both_halves_across_many_cards() {
    for (source, target, after) in [("C", "A card 1", false), ("C", "A card 2", true), ("B", "A card 1", true), ("B", "A card 2", false)] {
        let mut h = harness(mixed_tree(), vec2(520.0, 900.0));
        let source_rect = h.get_by_label(source).rect();
        let target_rect = h.get_by_label(target).rect();
        let point = if after { pos2(target_rect.right() - 2.0, target_rect.center().y) } else { pos2(target_rect.left() + 2.0, target_rect.center().y) };
        pointer_drag(&mut h, source_rect.center(), point);
        let order = &h.state().0.layout.hierarchy_order[PANEL]["A"];
        let moving = HierarchyOrderEntry::Group(source.to_owned());
        let target = HierarchyOrderEntry::Item(if target == "A card 1" { "a1" } else { "a2" }.into());
        let moving_index = order.iter().position(|entry| entry == &moving).expect("moved group in mixed order");
        let target_index = order.iter().position(|entry| entry == &target).expect("card anchor remains in mixed order");
        assert_eq!(moving_index < target_index, !after, "source={source}, target={target:?}, after={after}: {order:?}");
    }
}

#[test]
fn actual_parent_indent_lane_and_child_header_before_area_resolve_distinct_destinations() {
    for offset in [-5.0, -4.0, -2.0, -1.0] {
        let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
        let source = h.get_by_label("C").rect().center();
        let parent_header = h.get_by_label("A").rect();
        let lower_header = h.get_by_label("B").rect();
        let x = if offset < -3.0 { parent_header.left() + 2.0 } else { lower_header.left() + 2.0 };
        let point = pos2(x.min(lower_header.right() - 2.0), lower_header.top() + offset);
        pointer_drag(&mut h, source, point);
        let a = &h.state().0.layout.hierarchy_order[PANEL]["A"];
        assert_eq!(a.iter().filter(|entry| **entry == HierarchyOrderEntry::Group("C".into())).count(), 1);
        let c_index = a.iter().position(|entry| *entry == HierarchyOrderEntry::Group("C".into())).unwrap();
        let b_index = a.iter().position(|entry| *entry == HierarchyOrderEntry::Group("B".into())).unwrap();
        if offset < -3.0 {
            let last_inner_index = a.iter().position(|entry| *entry == HierarchyOrderEntry::Item("a3".into())).unwrap();
            assert!(c_index > last_inner_index, "upper gap half appends after the upper group's last direct child: {a:?}");
        } else {
            assert!(c_index < b_index, "lower gap half inserts before the lower group: {a:?}");
        }
    }
}

#[test]
fn actual_group_header_before_band_owns_the_row_above_its_header() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_root_item_before_group("A", "a1", "B"));
    let source = h.get_by_label("C").rect().center();
    let card = h.get_by_label("A card 1").rect();
    let lower_group = h.get_by_label("B").rect();
    assert!(card.bottom() <= lower_group.top(), "the root card should be the immediately preceding sibling: card={card:?}, group={lower_group:?}");

    let target = pos2(card.center().x, lower_group.top() - 4.0);
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render card-to-group sibling marker");
    let ppp = h.ctx.pixels_per_point();
    let group_line_y = (lower_group.top() * ppp).round() as i32;
    let group_x0 = (lower_group.left() * ppp).round() as i32;
    let group_x1 = (lower_group.right() * ppp).round() as i32;
    let has_group_line = |x: i32| {
        (group_line_y - 3..=group_line_y + 3)
            .any(|y| x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() && image.get_pixel(x as u32, y as u32).0[..3] == accent[..3])
    };
    assert!(
        (group_x0..=group_x1).filter(|x| has_group_line(*x)).count() > (group_x1 - group_x0) as usize * 3 / 4,
        "the group's full-width Before area owns the space above its header; group={lower_group:?}, y={group_line_y}"
    );
    h.event(Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let root_order = &h.state().0.layout.hierarchy_order[PANEL][""];
    let card_index = root_order.iter().position(|entry| *entry == HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() }).unwrap();
    let dragged_index = root_order.iter().position(|entry| *entry == HierarchyOrderEntry::Group("C".into())).unwrap();
    let lower_index = root_order.iter().position(|entry| *entry == HierarchyOrderEntry::Group("B".into())).unwrap();
    assert_eq!(dragged_index, card_index + 1, "the group Before target inserts immediately after the preceding card: {root_order:?}");
    assert_eq!(lower_index, dragged_index + 1, "the target group remains after the moved group: {root_order:?}");
}

#[test]
fn actual_card_above_group_lower_half_shows_only_the_groups_upper_horizontal_marker() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_root_item_before_group("A", "a1", "B"));
    let source = h.get_by_label("C").rect().center();
    let card = h.get_by_label("A card 1").rect();
    let lower_group = h.get_by_label("B").rect();
    let target = pos2(card.center().x, lower_group.top() - 2.0);
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render lower card-to-group sibling marker");
    let ppp = h.ctx.pixels_per_point();
    let group_line_y = (lower_group.top() * ppp).round() as i32;
    let group_x0 = (lower_group.left() * ppp).round() as i32;
    let group_x1 = (lower_group.right() * ppp).round() as i32;
    let has_group_line = |x: i32| {
        (group_line_y - 3..=group_line_y + 3)
            .any(|y| x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() && image.get_pixel(x as u32, y as u32).0[..3] == accent[..3])
    };
    assert!(
        (group_x0..=group_x1).filter(|x| has_group_line(*x)).count() > (group_x1 - group_x0) as usize * 3 / 4,
        "lower half of a card→group boundary must paint the group's upper horizontal edge; group={lower_group:?}, y={group_line_y}"
    );
    let card_x = (card.right() * ppp).round() as i32;
    let card_y0 = (card.top() * ppp).round() as i32;
    let card_y1 = (card.bottom() * ppp).round() as i32;
    let has_card_edge = |y: i32| {
        (card_x - 3..=card_x + 3)
            .any(|x| x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() && image.get_pixel(x as u32, y as u32).0[..3] == accent[..3])
    };
    assert!(
        (card_y0..=card_y1).filter(|y| has_card_edge(*y)).count() < (card_y1 - card_y0) as usize / 4,
        "lower half must not also paint the preceding card's right edge; card={card:?}, x={card_x}"
    );

    h.event(Event::PointerButton { pos: target, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let root_order = &h.state().0.layout.hierarchy_order[PANEL][""];
    let card_index = root_order.iter().position(|entry| *entry == HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() }).unwrap();
    let dragged_index = root_order.iter().position(|entry| *entry == HierarchyOrderEntry::Group("C".into())).unwrap();
    let lower_index = root_order.iter().position(|entry| *entry == HierarchyOrderEntry::Group("B".into())).unwrap();
    assert_eq!(dragged_index, card_index + 1, "the lower half should insert the dragged group immediately after the root card: {root_order:?}");
    assert_eq!(lower_index, dragged_index + 1, "the lower group should remain immediately after the dragged group: {root_order:?}");
    assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), None, "the lower-half drop remains at the root sibling level");
}

#[test]
fn actual_nested_item_above_group_lower_half_drops_group_as_parent_sibling() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_nested_item_before_group());
    let source = h.get_by_label("C").rect().center();
    let card = h.get_by_label("A card 1").rect();
    let lower_group = h.get_by_label("B").rect();
    assert!(card.bottom() <= lower_group.top(), "the nested item should be the immediately preceding sibling: card={card:?}, group={lower_group:?}");

    let target = pos2(card.center().x, lower_group.top() - 2.0);
    pointer_drag(&mut h, source, target);

    let siblings = &h.state().0.layout.hierarchy_order[PANEL]["A"];
    let card_index = siblings.iter().position(|entry| *entry == HierarchyOrderEntry::Item("a1".into())).unwrap();
    let dragged_index = siblings.iter().position(|entry| *entry == HierarchyOrderEntry::Group("C".into())).unwrap();
    let lower_index = siblings.iter().position(|entry| *entry == HierarchyOrderEntry::Group("B".into())).unwrap();
    assert_eq!(dragged_index, card_index + 1, "the lower half should insert C immediately after the nested item: {siblings:?}");
    assert_eq!(lower_index, dragged_index + 1, "B should remain immediately after C under A: {siblings:?}");
    assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), Some("A"));
}

#[test]
fn actual_parent_indent_gutter_drops_into_parent_across_nested_child_header() {
    let offset = 1.0;
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let source = h.get_by_label("C").rect().center();
    let parent_header = h.get_by_label("A").rect();
    let child_header = h.get_by_label("B").rect();
    let boundary = child_header.top();
    let point = pos2(parent_header.left() + 2.0, boundary + offset);

    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (point - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);

    let children = &h.state().0.layout.hierarchy_order[PANEL]["A"];
    assert!(children.contains(&HierarchyOrderEntry::Group("C".into())), "parent indent gutter appends into A at offset {offset}: {children:?}");
    assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), Some("A"));
}

#[test]
fn actual_group_header_before_area_inserts_after_the_preceding_root_subtree() {
    for (offset, upper) in [(-5.0, true), (-1.0, false)] {
        let mut groups = nested_group_tree();
        groups.push(group("D", vec![]));
        let mut h = harness_with_state(groups, vec2(520.0, 900.0), with_b_nested_in_a());
        let source = h.get_by_label("D").rect().center();
        let lower_header = h.get_by_label("C").rect();
        let point = pos2(lower_header.center().x, lower_header.top() + offset);
        pointer_drag(&mut h, source, point);

        if upper {
            let root = &h.state().0.layout.hierarchy_order[PANEL][""];
            let d_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("D".into())).expect("D should remain a root sibling");
            let a_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("A".into())).unwrap();
            let c_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("C".into())).unwrap();
            assert!(a_index < d_index && d_index < c_index, "upper half should append after the preceding root subtree: {root:?}");
            assert!(!h.state().0.layout.hierarchy_order[PANEL]["A"].contains(&HierarchyOrderEntry::Group("D".into())));
        } else {
            let root = &h.state().0.layout.hierarchy_order[PANEL][""];
            let d_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("D".into())).unwrap();
            let c_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("C".into())).unwrap();
            assert!(d_index < c_index, "lower half should insert D before C at the root level: {root:?}");
        }
    }
}

#[test]
fn actual_open_group_bottom_is_a_sibling_boundary_after_its_visible_subtree() {
    let offset = 1.0;
    let groups = vec![group("A", vec![item("a1", "A card", &[])]), group("B", vec![item("b1", "B card", &[])])];
    let mut h = harness_with_state(groups, vec2(520.0, 900.0), with_root_item_between_groups("B", "b1"));
    let group_card = h.get_by_label("A card").rect();
    let source_rect = h.get_by_label("B card").rect();
    let source = source_rect.center();
    let boundary = (group_card.bottom() + source_rect.top()) * 0.5;
    let point = pos2(group_card.center().x, boundary + offset);
    pointer_drag(&mut h, source, point);

    let group_after = test_drop_geometry(&h)
        .hits
        .into_iter()
        .find(|(object, area, _, _)| object == &format!("GroupHeader({:?})", PickerId::group("A")) && *area == DropArea::After)
        .expect("open group should own its trailing boundary");
    assert!(group_after.2.top() > group_card.bottom(), "group boundary hit target must start after the final child's hit target");
    assert_eq!(group_after.2.height(), 9.0, "open-group bottom hit area should extend three pixels farther down");
    assert_eq!(group_after.3.center().y, group_card.bottom(), "open-group indicator should sit in the gap immediately after the final child");
    assert!(group_after.2.top() >= group_after.3.bottom(), "the lower hit area should remain below and connected to the visible indicator");

    let root = h.state().0.layout.hierarchy_order[PANEL].get("").cloned().unwrap_or_default();
    let group_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("A".into())).unwrap();
    let card_index = root.iter().position(|entry| *entry == HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() }).unwrap();
    assert_eq!(card_index, group_index + 1, "group After keeps the card as the next root sibling at offset {offset}: {root:?}");
}

#[test]
fn actual_open_empty_group_uses_the_same_bottom_drop_area_as_a_closed_group() {
    let groups = vec![group("A", vec![]), group("B", vec![item("b1", "B card", &[])])];
    let mut h = harness(groups, vec2(520.0, 900.0));
    let header =
        test_last_group_headers(&h.ctx, PANEL).into_iter().find(|(name, _)| name == "A").map(|(_, rect)| rect).expect("empty group header should be laid out");
    let source = h.get_by_label("B card").rect().center();
    pointer_drag(&mut h, source, pos2(header.center().x, header.bottom() + 2.0));

    let group_after = test_drop_geometry(&h)
        .hits
        .into_iter()
        .find(|(object, area, _, _)| object == &format!("GroupHeader({:?})", PickerId::group("A")) && *area == DropArea::After)
        .expect("empty open group should own its trailing boundary");
    assert_eq!(group_after.2.top(), header.bottom() - 6.0, "empty open group should retain the closed-group bottom hit area's upper edge");
    assert_eq!(group_after.2.bottom(), header.bottom() + 6.0, "empty open group should retain the closed-group bottom hit area's lower edge");
    assert_eq!(group_after.3.center().y, header.bottom(), "empty open group indicator should sit at the header's bottom edge");
}

#[test]
fn actual_open_nested_group_bottom_inserts_after_its_visible_subtree() {
    let offset = 3.0;
    let groups = vec![group("A", vec![item("a1", "A card", &[])]), group("B", vec![item("b1", "B card", &[])]), group("C", vec![item("c1", "C card", &[])])];
    let mut initial = PresetUi::default();
    initial.layout.nest_group(PANEL, &["A".into(), "B".into(), "C".into()], "A", Some("B"));
    initial.layout.set_hierarchy_order(PANEL, "B", vec![HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Item("b1".into())]);
    let mut h = harness_with_state(groups, vec2(520.0, 900.0), initial);
    let group_card = h.get_by_label("A card").rect();
    let sibling_card = h.get_by_label("B card").rect();
    let source = h.get_by_label("C card").rect().center();
    let boundary = (group_card.bottom() + sibling_card.top()) * 0.5;
    let point = pos2(group_card.center().x, boundary + offset);
    pointer_drag(&mut h, source, point);

    let siblings = &h.state().0.layout.hierarchy_order[PANEL]["B"];
    let group_index = siblings.iter().position(|entry| *entry == HierarchyOrderEntry::Group("A".into())).unwrap();
    let moved_index = siblings.iter().position(|entry| *entry == HierarchyOrderEntry::Item("c1".into())).unwrap();
    let next_card_index = siblings.iter().position(|entry| *entry == HierarchyOrderEntry::Item("b1".into())).unwrap();
    assert_eq!(moved_index, group_index + 1, "group After inserts the dragged card immediately after Group A at offset {offset}: {siblings:?}");
    assert_eq!(next_card_index, moved_index + 1, "the existing sibling card remains after the moved card: {siblings:?}");
    assert!(!h.state().0.layout.hierarchy_order[PANEL]["A"].contains(&HierarchyOrderEntry::Item("c1".into())));
}

#[test]
fn actual_nested_group_drag_cannot_create_self_or_descendant_cycles() {
    for (source, target) in [("A", "B"), ("B", "B")] {
        let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
        let before = h.state().0.layout.hierarchy_order.clone();
        let from = h.get_by_label(source).rect().center();
        let to = h.get_by_label(target).rect().center();
        pointer_drag(&mut h, from, to);
        assert_eq!(h.state().0.layout.hierarchy_order, before, "invalid source={source}, target={target}");
        assert!(h.state().1.is_empty());
    }
}

#[test]
fn actual_group_collapse_hides_descendants_and_reopening_restores_the_same_nodes() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    assert!(h.query_all_by_label("B card 1").next().is_some());
    let header_rect = h.get_by_label("B").rect();
    let header = header_rect.center();
    h.event(Event::PointerMoved(header));
    h.event(Event::PointerButton { pos: header, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: header, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(h.query_all_by_label("B card 1").next().is_some(), "clicking the group body selects it but does not collapse it");
    assert!(h.state().0.browser_node_selected(PANEL, &PickerId::group("B")));

    let disclosure = pos2(header_rect.left() + 9.0, header_rect.center().y);
    h.event(Event::PointerMoved(disclosure));
    h.event(Event::PointerButton { pos: disclosure, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: disclosure, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(h.query_all_by_label("B card 1").next().is_none());
    h.event(Event::PointerMoved(disclosure));
    h.event(Event::PointerButton { pos: disclosure, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: disclosure, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(h.query_all_by_label("B card 1").next().is_some());
}
