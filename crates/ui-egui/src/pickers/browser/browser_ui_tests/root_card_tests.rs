use super::*;

#[test]
fn actual_root_card_selection_keeps_its_source_group_identity() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_root_item_between_groups("A", "a1"));
    let card = h.get_by_label("A card 1").rect().center();
    h.event(Event::PointerMoved(card));
    h.event(Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);

    assert!(matches!(h.state().1.as_slice(), [BrowserAction::SelectItem { group, group_path, key }] if group == "A" && group_path.is_empty() && key == "a1"));
}

#[test]
fn root_cards_from_different_backing_groups_share_one_grid_and_keep_owner_identity() {
    let groups = nested_group_tree();
    let mut initial_state = with_consecutive_root_cards_from_different_groups();
    initial_state
        .layout
        .expanded_groups
        .extend(groups.iter().map(|group| format!("{PANEL}/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    let mut h = Harness::builder().with_size(vec2(520.0, 900.0)).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<BrowserAction>, Vec<(usize, usize)>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let (preset_ui, actions, painted) = state;
            let mut paint_item = |_: &egui::Ui, _: Rect, group: usize, item: usize, _: ItemPaintState| painted.push((group, item));
            let mut adapter = BrowserAdapter {
                panel: PANEL,
                groups: &groups,
                projection_keys: None,
                options: super::BrowserOptions {
                    canvas: Rect::NOTHING,
                    flush: false,
                    center_grid: false,
                    compact_context_menus: false,
                    domain_hierarchy_actions: false,
                    root_item_group: None,
                },
                capabilities: super::BrowserCapabilities {
                    item_drag: true,
                    item_drop: true,
                    group_drag: true,
                    selection: true,
                    activation: true,
                    ..Default::default()
                },
                item_context_menu: None,
                group_context_menu: None,
                nested_group_context_menu: None,
                canonical_hierarchy_move: None,
                rekey_hierarchy_after_move: None,
                hierarchy_item_move: None,
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            actions.extend(browser(ui, preset_ui, &mut adapter, 900.0));
        },
        (initial_state, Vec::new(), Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let first = h.get_by_label("A card 1").rect();
    let second = h.get_by_label("B card 1").rect();
    assert_eq!(first.top(), second.top(), "adjacent root cards must occupy the same grid row");
    assert!(second.left() >= first.right(), "the second backing group's card must share the horizontal bunch: {first:?}, {second:?}");
    assert!(h.state().2.contains(&(0, 0)), "the first card must paint through its owning group and item index");
    assert!(h.state().2.contains(&(1, 0)), "the second card must paint through its owning group and item index");

    let point = second.center();
    h.event(Event::PointerMoved(point));
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().0.browser_node_selected(PANEL, &PickerId::item("B", "b1")));
    assert!(matches!(h.state().1.last(), Some(BrowserAction::SelectItem { group, key, .. }) if group == "B" && key == "b1"));
}

#[test]
fn root_cards_from_different_backing_groups_remain_rows_in_list_mode() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let mut state = with_consecutive_root_cards_from_different_groups();
    state.display_modes.insert(PANEL.to_owned(), Mode::SmallList);
    state.wrap_list.insert(PANEL.to_owned(), false);
    let h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), state, true);
    let first = h.get_by_label("A card 1").rect();
    let second = h.get_by_label("B card 1").rect();

    assert_eq!(first.left(), second.left());
    assert!(second.top() > first.top(), "list mode keeps one card per row: {first:?}, {second:?}");
}

#[test]
fn actual_root_cards_reorder_each_other_without_losing_owner_identity() {
    for (source_label, target_label, after) in [("B card 1", "A card 1", false), ("A card 1", "B card 1", true)] {
        let mut initial = PresetUi::default();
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
        let source = h.get_by_label(source_label).rect().center();
        let target_rect = h.get_by_label(target_label).rect();
        let source_rect = h.get_by_label(source_label).rect();
        assert_eq!(source_rect.top(), target_rect.top(), "cross-owner root cards must be one horizontal grid before drag");
        assert!(source_rect.left() != target_rect.left(), "the two cards must have distinct columns");
        let target_id = if target_label == "A card 1" { PickerId::item("A", "a1") } else { PickerId::item("B", "b1") };
        let target_area = if after { DropArea::After } else { DropArea::Before };
        let target_geometry = test_drop_geometry(&h)
            .hits
            .into_iter()
            .find(|(object, area, _, _)| object == &format!("Card({target_id:?})") && *area == target_area)
            .expect("the root card should register its own edge target");
        let target = target_geometry.2.center();

        pointer_drag(&mut h, source, target);

        assert_eq!(
            h.state().0.layout.hierarchy_order[PANEL][""],
            [
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() },
                HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
                HierarchyOrderEntry::Group("B".into()),
                HierarchyOrderEntry::Group("C".into()),
            ],
            "source={source_label}, target={target_label}, after={after}, full hierarchy={:?}",
            h.state().0.layout.hierarchy_order[PANEL]
        );
    }
}

#[test]
fn empty_group_can_be_dragged_between_root_cards_using_the_shared_card_gap() {
    let groups = vec![group("A", vec![item("a1", "A card", &[])]), group("B", vec![item("b1", "B card", &[])]), group("Empty", Vec::new())];
    let mut initial = PresetUi::default();
    initial.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
            HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() },
            HierarchyOrderEntry::Group("Empty".into()),
            HierarchyOrderEntry::Group("A".into()),
            HierarchyOrderEntry::Group("B".into()),
        ],
    );
    let mut h = harness_with_state(groups, vec2(520.0, 900.0), initial);
    let source = h.get_by_label("Empty").rect().center();
    let first = h.get_by_label("A card").rect();
    let second = h.get_by_label("B card").rect();
    assert_eq!(first.top(), second.top(), "the root cards share one grid row");
    let gap_midpoint = pos2((first.right() + second.left()) * 0.5, first.center().y);

    pointer_drag(&mut h, source, gap_midpoint);

    let root = &h.state().0.layout.hierarchy_order[PANEL][""];
    let first_card = root.iter().position(|entry| *entry == HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() }).unwrap();
    let empty_group = root.iter().position(|entry| *entry == HierarchyOrderEntry::Group("Empty".into())).unwrap();
    let second_card = root.iter().position(|entry| *entry == HierarchyOrderEntry::RootItem { group: "B".into(), key: "b1".into() }).unwrap();
    assert_eq!(empty_group, first_card + 1, "the empty group is inserted immediately after the first card: {root:?}");
    assert_eq!(second_card, empty_group + 1, "the second card remains immediately after the empty group: {root:?}");
}

#[test]
fn empty_group_can_be_dragged_to_the_absolute_start_of_the_root_sequence() {
    let groups = vec![group("A", vec![item("a1", "A card", &[])]), group("Empty", Vec::new())];
    let mut initial = PresetUi::default();
    initial.layout.set_hierarchy_order(
        PANEL,
        "",
        vec![
            HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
            HierarchyOrderEntry::Group("Empty".into()),
            HierarchyOrderEntry::Group("A".into()),
        ],
    );
    let mut h = harness_with_state(groups, vec2(520.0, 900.0), initial);
    let source = h.get_by_label("Empty").rect().center();
    let first_card = h.get_by_label("A card").rect();
    let target = pos2(first_card.left() + 2.0, first_card.center().y);

    pointer_drag(&mut h, source, target);

    let root = &h.state().0.layout.hierarchy_order[PANEL][""];
    assert_eq!(root.first(), Some(&HierarchyOrderEntry::Group("Empty".into())), "the empty group should be the first root sibling: {root:?}");
}

#[test]
fn active_root_card_drop_between_cards_paints_a_vertical_insertion_marker() {
    let mut initial = PresetUi::default();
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
    let target_card = h.get_by_label("A card 1").rect();
    let target = pos2(target_card.left() + 0.5, target_card.center().y);
    h.event(Event::PointerMoved(source));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: source, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=8 {
        h.event(Event::PointerMoved(source + (target - source) * (step as f32 / 8.0)));
        h.run_steps(1);
    }

    let accent = crate::theme::Tokens::get(&h.ctx).accent.to_array();
    let image = h.render().expect("render root card insertion preview");
    let ppp = h.ctx.pixels_per_point();
    let x = (target_card.left() * ppp).round() as i32;
    let y = (target_card.center().y * ppp).round() as i32;
    let geometry = test_drop_geometry(&h);
    let browser_clip = geometry.browser_parent_clip;
    let leading_marker = geometry
        .hits
        .iter()
        .find(|(object, area, hit, _)| object.starts_with("Card(") && *area == DropArea::Before && (hit.center().y - target_card.center().y).abs() < 0.1)
        .map(|(_, _, _, marker)| *marker)
        .expect("the target card's leading insertion marker");
    assert_eq!(leading_marker.width(), 3.0, "leading insertion marker should retain its standard thickness");
    let first_pixel = (leading_marker.left() * ppp).floor() as i32;
    let end_pixel = (leading_marker.right() * ppp).ceil() as i32;
    let top_pixel = (leading_marker.top() * ppp).floor() as i32;
    let bottom_pixel = (leading_marker.bottom() * ppp).ceil() as i32;
    let visible_columns = (first_pixel..end_pixel)
        .filter(|px| {
            (top_pixel..bottom_pixel).any(|py| {
                *px >= 0
                    && py >= 0
                    && (*px as u32) < image.width()
                    && (py as u32) < image.height()
                    && image.get_pixel(*px as u32, py as u32).0[..3] == accent[..3]
            })
        })
        .count();
    assert_eq!(
        visible_columns, 4,
        "all four columns of the leading insertion marker must be visible; marker={leading_marker:?}, card={target_card:?}, clip={browser_clip:?}"
    );
    let has_accent = (x - 2..=x + 2).any(|px| {
        (y - 2..=y + 2).any(|py| {
            px >= 0 && py >= 0 && (px as u32) < image.width() && (py as u32) < image.height() && image.get_pixel(px as u32, py as u32).0[..3] == accent[..3]
        })
    });

    assert!(has_accent, "the insertion marker between root cards should be vertical at the target card's leading edge");
    let horizontal_marker_pixels = (x + 3..((target_card.right() * ppp).round() as i32 - 3))
        .filter(|px| {
            (y - 1..=y + 1).any(|py| {
                *px >= 0
                    && py >= 0
                    && (*px as u32) < image.width()
                    && (py as u32) < image.height()
                    && image.get_pixel(*px as u32, py as u32).0[..3] == accent[..3]
            })
        })
        .count();
    assert_eq!(horizontal_marker_pixels, 0, "an interior card insertion must not paint a horizontal marker across the card");
}

#[test]
fn actual_card_drag_commits_before_and_after_positions_for_multiple_source_target_pairs() {
    for (source_key, source_label, target_key, target_label, after, expected_index) in [
        ("a1", "A card 1", "a2", "A card 2", false, 0),
        ("a1", "A card 1", "a2", "A card 2", true, 1),
        ("a3", "A card 3", "a1", "A card 1", false, 0),
        ("a3", "A card 3", "a1", "A card 1", true, 1),
    ] {
        let mut h = harness(nested_group_tree(), vec2(520.0, 900.0));
        let source = h.get_by_label(source_label).rect().center();
        let target_rect = h.get_by_label(target_label).rect();
        let target = if after { pos2(target_rect.right() - 2.0, target_rect.center().y) } else { pos2(target_rect.left() + 2.0, target_rect.center().y) };
        pointer_drag(&mut h, source, target);
        assert_eq!(h.state().2, [("A".into(), source_key.into(), "A".into(), expected_index)], "source={source_key}, target={target_key}, after={after}");
    }
}

#[test]
fn earlier_unrelated_browser_does_not_consume_another_browsers_release_payload() {
    let groups = nested_group_tree();
    let mut initial = PresetUi::default();
    for panel in ["unrelated-browser", "target-browser"] {
        initial.layout.expanded_groups.extend(groups.iter().map(|group| format!("{panel}/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
        initial.sizes.insert(panel.to_owned(), 40.0);
    }

    let mut h = Harness::builder().with_size(vec2(1040.0, 900.0)).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<(String, String, String, usize)>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let (preset_ui, item_moves) = state;
            ui.columns(2, |columns| {
                let mut decoy_paint_item = |_: &egui::Ui, _: Rect, _: usize, _: usize, _: ItemPaintState| {};
                let mut decoy = BrowserAdapter {
                    panel: "unrelated-browser",
                    groups: &groups,
                    projection_keys: None,
                    options: BrowserOptions {
                        canvas: Rect::NOTHING,
                        flush: false,
                        center_grid: false,
                        compact_context_menus: false,
                        domain_hierarchy_actions: false,
                        root_item_group: None,
                    },
                    capabilities: BrowserCapabilities {
                        item_drag: true,
                        item_drop: true,
                        group_drag: true,
                        selection: true,
                        activation: true,
                        ..Default::default()
                    },
                    item_context_menu: None,
                    group_context_menu: None,
                    nested_group_context_menu: None,
                    canonical_hierarchy_move: None,
                    rekey_hierarchy_after_move: None,
                    hierarchy_item_move: None,
                    hierarchy_group_move: None,
                    paint_group: None,
                    paint_item: &mut decoy_paint_item,
                    paint_list_item: None,
                };
                browser(&mut columns[0], preset_ui, &mut decoy, 850.0);

                let mut target_paint_item = |_: &egui::Ui, _: Rect, _: usize, _: usize, _: ItemPaintState| {};
                let mut commit_target_move = |source_group: &str, key: &str, target_group: &str, index: usize| {
                    item_moves.push((source_group.to_owned(), key.to_owned(), target_group.to_owned(), index));
                    Ok(())
                };
                let mut target = BrowserAdapter {
                    panel: "target-browser",
                    groups: &groups,
                    projection_keys: None,
                    options: BrowserOptions {
                        canvas: Rect::NOTHING,
                        flush: false,
                        center_grid: false,
                        compact_context_menus: false,
                        domain_hierarchy_actions: false,
                        root_item_group: None,
                    },
                    capabilities: BrowserCapabilities {
                        item_drag: true,
                        item_drop: true,
                        group_drag: true,
                        selection: true,
                        activation: true,
                        ..Default::default()
                    },
                    item_context_menu: None,
                    group_context_menu: None,
                    nested_group_context_menu: None,
                    canonical_hierarchy_move: None,
                    rekey_hierarchy_after_move: None,
                    hierarchy_item_move: Some(&mut commit_target_move),
                    hierarchy_group_move: None,
                    paint_group: None,
                    paint_item: &mut target_paint_item,
                    paint_list_item: None,
                };
                browser(&mut columns[1], preset_ui, &mut target, 850.0);
            });
        },
        (initial, Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);

    let source = h.query_all_by_label("A card 1").map(|node| node.rect()).max_by(|left, right| left.center().x.total_cmp(&right.center().x)).unwrap().center();
    let first_target = h.query_all_by_label("B card 1").map(|node| node.rect()).max_by(|left, right| left.center().x.total_cmp(&right.center().x)).unwrap();
    let second_target = h.query_all_by_label("B card 2").map(|node| node.rect()).max_by(|left, right| left.center().x.total_cmp(&right.center().x)).unwrap();
    let destination = pos2((first_target.right() + second_target.left()) * 0.5, first_target.center().y);

    pointer_drag(&mut h, source, destination);

    assert_eq!(
        h.state().1,
        [("A".into(), "a1".into(), "B".into(), 1)],
        "the target browser must receive and commit the release after the unrelated browser has resolved first"
    );
}
