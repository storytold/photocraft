use super::*;

#[test]
fn root_append_after_group_uses_the_root_group_row_width() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let source = h.get_by_label("B card 1").rect().center();
    let last_card = h.get_by_label("C card 1").rect();
    let last_group = test_last_group_headers(&h.ctx, PANEL).into_iter().find(|(name, _)| name == "C").map(|(_, rect)| rect).unwrap();
    let target = pos2(last_card.center().x, last_card.bottom() + 8.0);

    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render root append preview");
    let ppp = h.ctx.pixels_per_point();
    let y = (last_card.bottom() * ppp).round() as i32;
    let has_accent_at = |x: u32| (y - 3..=y + 3).any(|py| py >= 0 && (py as u32) < image.height() && image.get_pixel(x, py as u32).0[..3] == accent[..3]);
    assert!(
        has_accent_at((last_group.left() * ppp).round() as u32),
        "root append marker should reach the left edge of the root group row; group={last_group:?}"
    );
    assert!(
        has_accent_at((last_group.right() * ppp).round() as u32 - 1),
        "root append marker should stop at the right edge of the root group row; group={last_group:?}, image width={}",
        image.width()
    );
}

#[test]
fn root_end_after_a_card_uses_the_cards_vertical_trailing_marker() {
    let mut state = with_b_nested_in_a();
    state.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::Group("C".into()),
            HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() },
        ],
    );
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), state);
    let source = h.get_by_label("A").rect().center();
    let last_card = h.get_by_label("B card 1").rect();
    let trailing_marker = test_drop_geometry(&h)
        .hits
        .into_iter()
        .find(|(object, area, _, _)| object == "RootSequence(None)" && *area == DropArea::Append)
        .map(|(_, _, _, marker)| marker)
        .expect("root trailing-card marker");
    assert_eq!(trailing_marker.center().x, last_card.right() + 1.0, "root trailing marker should be centered in the 2px gap after the card");
    let target = pos2(last_card.center().x, last_card.bottom() + 8.0);
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render root card append preview");
    let ppp = h.ctx.pixels_per_point();
    let x = ((last_card.right() + 1.0) * ppp).round() as i32;
    let y = (last_card.center().y * ppp).round() as i32;
    let has_accent = |px: i32, py: i32| {
        (px - 2..=px + 2).any(|x| {
            (py - 2..=py + 2).any(|y| {
                x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() && image.get_pixel(x as u32, y as u32).0[..3] == accent[..3]
            })
        })
    };
    assert!(
        has_accent(x, y),
        "root append after a card should show its vertical trailing edge; last_card={last_card:?}, ppp={ppp}, image={}x{}, order={:?}",
        image.width(),
        image.height(),
        h.state().0.layout.hierarchy_order[PANEL]
    );
    assert!(!has_accent(2, (last_card.bottom() * ppp).round() as i32), "card append should not draw a full-width line");
    assert!(!has_accent(image.width() as i32 - 3, (last_card.bottom() * ppp).round() as i32), "card append should not draw a full-width line");
}

#[test]
fn empty_open_groups_do_not_register_indentation_drop_areas() {
    let groups = vec![group("Empty", Vec::new()), group("Has cards", vec![item("b1", "Card", &[])])];
    let h = harness_with_state(groups, vec2(520.0, 900.0), PresetUi::default());
    let geometry = test_drop_geometry(&h);

    assert!(
        geometry.indentation_lanes.iter().all(|(name, _)| name != "Empty"),
        "an expanded group with no visible container height must not own an indentation lane: {:?}",
        geometry.indentation_lanes
    );
}

#[test]
fn indentation_drop_indicator_spans_the_full_row_while_hit_area_stays_in_the_gutter() {
    use crate::pickers::browser::dragging::DropArea;

    let h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let geometry = test_drop_geometry(&h);
    let lane = geometry.indentation_lanes.iter().find(|(name, _)| name == "A").map(|(_, rect)| *rect).expect("parent A indentation lane");
    let (hit, marker) = geometry
        .hits
        .iter()
        .find(|(object, area, _, _)| object.starts_with("IndentationLane") && *area == DropArea::Append)
        .map(|(_, _, hit, marker)| (*hit, *marker))
        .expect("indentation lane insertion marker");
    let group_row = test_last_group_headers(&h.ctx, PANEL).into_iter().find(|(name, _)| name == "A").map(|(_, rect)| rect).expect("parent A row");

    assert_eq!(marker.left(), lane.left(), "marker should start at the lane's left edge");
    assert_eq!(marker.right(), group_row.right(), "marker should span the full row to its right edge");
    assert_eq!(hit, lane, "the hit area should remain confined to the existing indentation gutter");
}

#[test]
fn root_end_after_a_group_uses_the_group_row_width_not_the_browser_viewport() {
    use crate::pickers::browser::dragging::DropArea;

    let h = harness(nested_group_tree(), vec2(520.0, 900.0));
    let geometry = test_drop_geometry(&h);
    let last_group = test_last_group_headers(&h.ctx, PANEL).into_iter().find(|(name, _)| name == "C").map(|(_, rect)| rect).expect("last root group header");
    let marker = geometry
        .hits
        .iter()
        .find(|(object, area, _, _)| object == "RootSequence(None)" && *area == DropArea::Append)
        .map(|(_, _, _, marker)| *marker)
        .expect("root-end insertion marker");

    assert_eq!(marker.left(), last_group.left(), "root-end marker should align with the root group's left edge");
    assert_eq!(marker.right(), last_group.right(), "root-end marker should stop at the root group's right edge");
}

#[test]
fn horizontal_insertion_markers_are_four_points_thick() {
    use crate::pickers::browser::dragging::DropArea;

    let h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let geometry = test_drop_geometry(&h);
    let group_before = geometry
        .hits
        .iter()
        .find(|(object, area, _, _)| object.starts_with("GroupHeader") && *area == DropArea::Before)
        .map(|(_, _, _, marker)| *marker)
        .expect("group Before marker");
    let indentation = geometry
        .hits
        .iter()
        .find(|(object, area, _, _)| object.starts_with("IndentationLane") && *area == DropArea::Append)
        .map(|(_, _, _, marker)| *marker)
        .expect("indentation marker");

    assert_eq!(group_before.height(), 4.0, "group boundary line should be centered in the 2px row gap");
    assert_eq!(indentation.height(), 4.0, "indentation line should be centered in the 2px row gap");
}

#[test]
fn grid_card_sibling_hit_areas_meet_at_the_visual_gap_midpoint() {
    use crate::pickers::browser::dragging::DropArea;

    let h = harness(nested_group_tree(), vec2(520.0, 900.0));
    let geometry = test_drop_geometry(&h);
    let card = h.get_by_label("A card 1").rect();
    let next_card = h.get_by_label("A card 2").rect();
    let card_debug = format!("{:?}", PickerId::item("A", "a1"));
    let (before, after, before_marker, after_marker) = geometry.hits.iter().filter(|(object, _, _, _)| object.contains(&card_debug)).fold(
        (None, None, None, None),
        |(before, after, before_marker, after_marker), (_, area, hit, marker)| match area {
            DropArea::Before => (Some(*hit), after, Some(*marker), after_marker),
            DropArea::After => (before, Some(*hit), before_marker, Some(*marker)),
            _ => (before, after, before_marker, after_marker),
        },
    );
    let before = before.expect("card Before hit area");
    let after = after.expect("card After hit area");
    let before_marker = before_marker.expect("card Before indicator");
    let after_marker = after_marker.expect("card After indicator");

    assert_eq!(before.left(), card.left());
    assert_eq!(before.right(), card.center().x, "the Before area should own the left half of the card");
    assert_eq!(after.left(), card.center().x, "the After area should begin where the Before area ends");
    let next_before = geometry
        .hits
        .iter()
        .find(|(object, area, _, _)| object.contains(&format!("{:?}", PickerId::item("A", "a2"))) && *area == DropArea::Before)
        .map(|(_, _, hit, _)| *hit)
        .expect("next card Before hit area");
    let midpoint = (card.right() + next_card.left()) * 0.5;
    assert_eq!(after.right(), midpoint, "the After area should extend halfway into the gap after the card");
    assert_eq!(next_before.left(), midpoint, "the next card's Before area should begin at the same gap midpoint");
    assert_eq!(before_marker.width(), 3.0, "vertical card separators should retain their standard thickness");
    assert_eq!(after_marker.width(), 3.0, "vertical card separators should retain their standard thickness");
    assert_eq!(
        before_marker.center().x,
        (card.left() + 1.0).max(geometry.browser_parent_clip.left() + 2.0),
        "the leading marker stays fully visible when the first card touches the viewport edge"
    );
    assert_eq!(after_marker.center().x, card.right() + 1.0, "After indicator should be centered in the 2px visual gap after the card");
}

#[test]
fn root_leading_group_marker_renders_all_four_pixels_inside_the_picker_clip() {
    let mut h = harness(nested_group_tree(), vec2(520.0, 900.0));
    let first_header = h.get_by_label("A").rect();
    let source = h.get_by_label("B card 1").rect().center();
    let target = pos2(first_header.center().x, first_header.top() + 0.5);
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render root leading preview");
    let ppp = h.ctx.pixels_per_point();
    let left = (first_header.left() * ppp).round() as u32;
    let right = (first_header.right() * ppp).round() as u32;
    let top = (first_header.top() * ppp).round() as i32;
    let has_accent_at = |x: u32, y: i32| y >= 0 && (y as u32) < image.height() && image.get_pixel(x, y as u32).0[..3] == accent[..3];
    let rows: Vec<bool> = (top - 8..=top + 12).map(|y| has_accent_at(left + 4, y)).collect();
    assert!(
        rows.windows(4).any(|window| window.iter().all(|pixel| *pixel)),
        "leading group marker should render four consecutive pixels at the left edge; first_header={first_header:?}, top={top}, rows={rows:?}, image={}x{}",
        image.width(),
        image.height()
    );
    let right_rows: Vec<bool> = (top - 8..=top + 12).map(|y| has_accent_at(image.width() - 5, y)).collect();
    assert!(
        right_rows.windows(4).any(|window| window.iter().all(|pixel| *pixel)),
        "leading group marker should span the full browser width; rows={right_rows:?}, first_header={first_header:?}, right={right}"
    );
}

#[test]
fn root_leading_card_uses_its_vertical_leading_marker() {
    let mut state = with_root_item_between_groups("A", "a1");
    state.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::Group("B".into()),
            HierarchyOrderEntry::Group("C".into()),
        ],
    );
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), state);
    let first_card = h.get_by_label("A card 1").rect();
    let group_sibling = h.get_by_label("A").rect();
    assert_eq!(first_card.left(), group_sibling.left(), "root-level cards should align with root group siblings, without an extra indentation");
    let geometry = test_drop_geometry(&h);
    let leading_marker = geometry
        .hits
        .into_iter()
        .find(|(object, area, _, _)| object.starts_with("RootSequence(Some") && *area == DropArea::Before)
        .map(|(_, _, _, marker)| marker)
        .expect("root leading-card marker");
    assert_eq!(
        leading_marker.center().x,
        geometry.browser_parent_clip.left() + 2.0,
        "root leading marker should remain fully visible inside the viewport clip"
    );
    let source = h.get_by_label("A card 2").rect().center();
    let target = pos2(first_card.center().x, first_card.top() + 0.5);
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render root leading card preview");
    let ppp = h.ctx.pixels_per_point();
    let x = ((first_card.left() - 1.0) * ppp).round() as i32;
    let y = (first_card.center().y * ppp).round() as i32;
    let has_accent = |px: i32, py: i32| {
        (px - 2..=px + 2).any(|x| {
            (py - 2..=py + 2).any(|y| {
                x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() && image.get_pixel(x as u32, y as u32).0[..3] == accent[..3]
            })
        })
    };
    assert!(has_accent(x, y), "root prepend before a card should show its vertical leading edge");
    assert!(
        !has_accent(image.width() as i32 - 3, y),
        "card prepend should not draw a full-width horizontal line; first_card={first_card:?}, ppp={ppp}, image={}x{}",
        image.width(),
        image.height()
    );
}

#[test]
fn actual_nested_card_drop_between_root_groups_promotes_card_to_root_level() {
    let mut h = harness(nested_group_tree(), vec2(520.0, 900.0));
    let source = h.get_by_label("A card 1").rect().center();
    let b_header = h.get_by_label("B").rect();
    let target = pos2(b_header.center().x, b_header.top() - 1.0);

    pointer_drag(&mut h, source, target);

    let root_order = &h.state().0.layout.hierarchy_order[PANEL][""];
    assert!(
        root_order.contains(&HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() }),
        "the card dropped between root groups should become a root sibling; root order: {root_order:?}"
    );
    assert!(!h.state().0.layout.hierarchy_order[PANEL]["A"].contains(&HierarchyOrderEntry::Item("a1".into())));
    assert!(h.state().0.is_selected_item(PANEL, "A", &[], "a1"), "root promotion must retain the moved card's owning group identity");
}

#[test]
fn actual_nested_card_drop_before_first_root_group_promotes_card_to_root_front() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    let source = h.get_by_label("B card 1").rect().center();
    let first_header = h.get_by_label("A").rect();
    // The first-position insertion target sits on the group's top border without reserving space.
    let target = pos2(first_header.center().x, first_header.top());

    pointer_drag(&mut h, source, target);

    let root_order = &h.state().0.layout.hierarchy_order[PANEL][""];
    assert_eq!(root_order.first(), Some(&HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() }));
    assert_eq!(root_order.get(1), Some(&HierarchyOrderEntry::Group("A".into())));
    assert!(!h.state().0.layout.hierarchy_order[PANEL]["B"].contains(&HierarchyOrderEntry::Item("b1".into())));
}

#[test]
fn actual_root_card_drop_on_nested_group_header_is_committed() {
    let mut initial = with_b_nested_in_a();
    initial.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
            HierarchyOrderEntry::Group("C".into()),
        ],
    );
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), initial);
    let source = h.get_by_label("A card 1").rect().center();
    let target = h.get_by_label("B").rect().center();

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().2, [("A".into(), "a1".into(), "B".into(), 0)]);
}

#[test]
fn actual_root_card_drop_on_another_root_group_header_is_committed_in_reverse_direction() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_root_item_between_groups("B", "b1"));
    let source = h.get_by_label("B card 1").rect().center();
    let target = h.get_by_label("A").rect().center();

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().2, [("B".into(), "b1".into(), "A".into(), 0)]);
}

#[test]
fn actual_root_card_drop_on_root_group_header_with_multiple_root_cards_is_committed() {
    let mut initial = with_root_item_between_groups("A", "a1");
    initial.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
            HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() },
            HierarchyOrderEntry::Group("B".into()),
        ],
    );
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), initial);
    let source = h.get_by_label("B card 1").rect().center();
    let target = h.get_by_label("A").rect().center();

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().2, [("B".into(), "b1".into(), "A".into(), 0)]);
}
