use super::*;

#[test]
fn all_display_modes_allocate_the_exact_requested_card_height() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("one", "One card", &[])])];
    for (mode, expected_height) in
        [(Mode::TextOnly, 20.0), (Mode::SmallThumbnail, 32.0), (Mode::LargeThumbnail, 64.0), (Mode::SmallList, 20.0), (Mode::LargeList, 34.0)]
    {
        let mut state = PresetUi::default();
        state.display_modes.insert(PANEL.to_owned(), mode);
        let harness = harness_with_state(groups.clone(), vec2(520.0, 520.0), state);
        let rect = harness.query_all_by_label("One card").map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
        assert_eq!(rect.height(), expected_height, "display mode {mode:?} allocated {rect:?}");
    }
}

#[test]
fn wrapped_list_uses_fixed_width_column_major_flow_and_shift_selection_order() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("a1", "Card 1", &[]), item("a2", "Card 2", &[]), item("a3", "Card 3", &[]), item("a4", "Card 4", &[])])];
    let mut state = PresetUi::default();
    state.display_modes.insert(PANEL.to_owned(), Mode::SmallList);
    state.wrap_list.insert(PANEL.to_owned(), true);
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), state);

    let first = harness.get_by_label("Card 1").rect();
    let second = harness.get_by_label("Card 2").rect();
    let third = harness.get_by_label("Card 3").rect();
    assert_eq!(first.width(), 198.0);
    assert_eq!(second.width(), 198.0);
    assert_eq!(first.left(), second.left());
    assert!(second.top() > first.top(), "second item should be below the first in column one");
    assert!(third.left() > first.left(), "third item should begin column two");
    assert_eq!(third.top(), first.top(), "third item should return to the top of column two");

    let click = |harness: &mut Harness<'static, UiTestState>, point: Pos2, modifiers: Modifiers| {
        harness.hover_at(point);
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers });
        harness.run_steps(2);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run_steps(1);
    };
    click(&mut harness, second.center(), Modifiers::NONE);
    click(&mut harness, third.center(), Modifiers::SHIFT);

    let selected = &harness.state().0.browser_selection[PANEL];
    assert!(selected.contains(&PickerId::item("A", "a2")));
    assert!(selected.contains(&PickerId::item("A", "a3")));
    assert_eq!(selected.len(), 2, "Shift-selection should follow the visual column-major order");
}

#[test]
fn custom_sized_cards_flow_horizontally_even_when_list_wrapping_is_enabled() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("a1", "Card 1", &[]), item("a2", "Card 2", &[]), item("a3", "Card 3", &[]), item("a4", "Card 4", &[])])];
    let mut state = PresetUi::default();
    state.display_modes.insert(PANEL.to_owned(), Mode::SmallList);
    state.wrap_list.insert(PANEL.to_owned(), true);
    state.custom_item_sizes.insert(PANEL.to_owned(), vec2(90.0, 64.0));
    let harness = harness_with_state(groups, vec2(320.0, 520.0), state);

    let first = harness.get_by_label("Card 1").rect();
    let second = harness.get_by_label("Card 2").rect();
    let fourth = harness.get_by_label("Card 4").rect();
    assert!(second.left() > first.left(), "custom-sized cards should advance horizontally within a row");
    assert_eq!(second.top(), first.top(), "the second card should remain on the first row");
    assert_eq!(fourth.left(), first.left(), "the fourth card should start the next row once the panel is narrow");
    assert!(fourth.top() > first.top(), "the fourth card should wrap below the first row");
}

#[test]
fn shift_selection_spans_visible_groups_and_cards_but_skips_collapsed_group_contents() {
    let groups = vec![group("A", vec![item("a1", "Hidden card A1", &[]), item("a2", "Hidden card A2", &[])]), group("B", vec![item("b1", "Card B1", &[])])];
    let mut state = PresetUi::default();
    state.layout.expanded_groups.insert(format!("{PANEL}/B"));
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), state);
    let click = |harness: &mut Harness<'static, UiTestState>, point: Pos2, modifiers: Modifiers| {
        harness.hover_at(point);
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers });
        harness.run_steps(2);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run_steps(1);
    };

    let first_group = harness.get_by_label("A").rect().center();
    let visible_card = harness.get_by_label("Card B1").rect().center();
    click(&mut harness, first_group, Modifiers::NONE);
    click(&mut harness, visible_card, Modifiers::SHIFT);

    let selected = &harness.state().0.browser_selection[PANEL];
    assert!(selected.contains(&PickerId::group("A")));
    assert!(selected.contains(&PickerId::group("B")));
    assert!(selected.contains(&PickerId::item("B", "b1")), "visible cards remain part of the same Shift range as group headers");
    assert_eq!(selected.len(), 3, "collapsed group contents must not leak into the visible Shift-selection range");
    assert!(!selected.contains(&PickerId::item("A", "a1")));
    assert!(!selected.contains(&PickerId::item("A", "a2")));
}

#[test]
fn selecting_multiple_group_headers_produces_a_group_rename_batch() {
    use crate::pickers::browser::context_menu::SelectionMenuModel;

    let groups = vec![group("A", vec![item("a1", "Card A1", &[])]), group("B", vec![item("b1", "Card B1", &[])])];
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), PresetUi::default());
    let click = |harness: &mut Harness<'static, UiTestState>, point: Pos2, modifiers: Modifiers| {
        harness.hover_at(point);
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers });
        harness.run_steps(2);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run_steps(1);
    };

    let first_group = harness.get_by_label("A").rect().center();
    let second_group = harness.get_by_label("B").rect().center();
    click(&mut harness, first_group, Modifiers::NONE);
    click(&mut harness, second_group, Modifiers::CTRL);

    let selected = &harness.state().0.browser_selection[PANEL];
    assert_eq!(selected, &std::collections::BTreeSet::from([PickerId::group("A"), PickerId::group("B")]));
    let summary = harness.state().0.browser_selection_snapshot[PANEL].clone();
    let menu = SelectionMenuModel::new(crate::pickers::browser::labels::PickerAsset::Brush, &summary);

    assert_eq!(menu.rename_label, "Rename Groups…");
    assert!(matches!(&menu.rename_action, Some(BrowserAction::BeginRenameSelection { targets }) if targets == &[
        crate::pickers::browser::selection::SelectionTarget::Group("A".into()),
        crate::pickers::browser::selection::SelectionTarget::Group("B".into()),
    ]));
}

#[test]
fn mixed_card_and_group_shift_selection_keeps_group_in_rename_and_delete_actions() {
    use crate::pickers::browser::context_menu::SelectionMenuModel;

    let groups = vec![group("A", vec![item("gradient-a", "Gradient A", &[])]), group("B", vec![item("gradient-b", "Gradient B", &[])])];
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), PresetUi::default());
    let click = |harness: &mut Harness<'static, UiTestState>, point: Pos2, modifiers: Modifiers| {
        harness.hover_at(point);
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers });
        harness.run_steps(2);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run_steps(1);
    };

    let gradient_b = harness.get_by_label("Gradient B").rect().center();
    let gradient_a = harness.get_by_label("Gradient A").rect().center();
    click(&mut harness, gradient_b, Modifiers::NONE);
    click(&mut harness, gradient_a, Modifiers::SHIFT);

    let selected = &harness.state().0.browser_selection[PANEL];
    assert_eq!(selected, &std::collections::BTreeSet::from([PickerId::item("A", "gradient-a"), PickerId::group("B"), PickerId::item("B", "gradient-b")]));
    let summary = harness.state().0.browser_selection_snapshot[PANEL].clone();
    let menu = SelectionMenuModel::new(crate::pickers::browser::labels::PickerAsset::Gradient, &summary);

    assert_eq!(menu.rename_label, "Rename Gradients…");
    assert!(
        matches!(&menu.rename_action, Some(BrowserAction::BeginRenameSelection { targets }) if targets == &[
            crate::pickers::browser::selection::SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "gradient-a".into() },
            crate::pickers::browser::selection::SelectionTarget::Item { group: "B".into(), path: Vec::new(), key: "gradient-b".into() },
            crate::pickers::browser::selection::SelectionTarget::Group("B".into()),
        ]),
        "rename request should preserve every explicitly selected target and rename cards before their group; resolved selection={summary:?}"
    );
    assert_eq!(menu.delete.label, "Delete Gradients…");
    assert!(matches!(menu.delete.actions.as_slice(), [
        BrowserAction::DeleteItem { group: item_group, key, .. },
        BrowserAction::DeleteGroup(group),
    ] if group == "B" && item_group == "A" && key == "gradient-a"));
}

#[test]
fn secondary_click_uses_the_same_modifier_selection_and_empty_clear_rules() {
    let groups = vec![group("A", vec![item("a1", "Card 1", &[]), item("a2", "Card 2", &[]), item("a3", "Card 3", &[])])];
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), PresetUi::default());
    let secondary_click = |harness: &mut Harness<'static, UiTestState>, point: Pos2, modifiers: Modifiers| {
        harness.hover_at(point);
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Secondary, pressed: true, modifiers });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Secondary, pressed: false, modifiers });
        harness.run_steps(2);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run_steps(1);
    };

    let first = harness.get_by_label("Card 1").rect().center();
    let second = harness.get_by_label("Card 2").rect().center();
    let third = harness.get_by_label("Card 3").rect().center();
    secondary_click(&mut harness, second, Modifiers::NONE);
    secondary_click(&mut harness, third, Modifiers::CTRL);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2, "Ctrl+right-click adds to selection");

    secondary_click(&mut harness, first, Modifiers::SHIFT);
    let selected = &harness.state().0.browser_selection[PANEL];
    assert!(selected.contains(&PickerId::item("A", "a1")));
    assert!(selected.contains(&PickerId::item("A", "a2")));
    assert!(!selected.contains(&PickerId::item("A", "a3")));

    let browser = super::last_browser_rect(&harness.ctx, PANEL).expect("browser viewport is recorded");
    // The test browser is allocated taller than the harness and then clipped by the scroll area.
    // Pick a point below the cards but inside the visible viewport, not in clipped content.
    secondary_click(&mut harness, pos2(browser.right() - 8.0, browser.top() + 400.0), Modifiers::NONE);
    assert!(harness.state().0.browser_selection.get(PANEL).is_none_or(|selection| selection.is_empty()), "right-clicking empty browser space clears selection");
}

#[test]
fn secondary_click_on_selected_item_preserves_multi_selection_for_context_menu() {
    let groups = vec![group("A", vec![item("a1", "Card 1", &[]), item("a2", "Card 2", &[]), item("a3", "Card 3", &[])])];
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), PresetUi::default());
    let click = |harness: &mut Harness<'static, UiTestState>, point: Pos2, button: PointerButton, modifiers: Modifiers| {
        harness.hover_at(point);
        harness.event(Event::ModifiersChanged(modifiers));
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button, pressed: true, modifiers });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button, pressed: false, modifiers });
        harness.run_steps(2);
    };
    let first = harness.get_by_label("Card 1").rect().center();
    let second = harness.get_by_label("Card 2").rect().center();

    click(&mut harness, first, PointerButton::Primary, Modifiers::NONE);
    click(&mut harness, second, PointerButton::Primary, Modifiers::CTRL);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2);

    click(&mut harness, first, PointerButton::Secondary, Modifiers::NONE);
    let selected = &harness.state().0.browser_selection[PANEL];
    assert_eq!(selected.len(), 2, "plain right-click on a selected item must preserve the multi-selection");
    assert!(selected.contains(&PickerId::item("A", "a1")));
    assert!(selected.contains(&PickerId::item("A", "a2")));
}

#[test]
fn secondary_long_press_selects_once_without_selecting_on_mouse_down() {
    let groups = vec![group("A", vec![item("a1", "Card 1", &[]), item("a2", "Card 2", &[]), item("a3", "Card 3", &[])])];
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), PresetUi::default());
    let first = harness.get_by_label("Card 1").rect().center();
    let second = harness.get_by_label("Card 2").rect().center();
    let third = harness.get_by_label("Card 3").rect().center();

    let primary_click = |harness: &mut Harness<'static, UiTestState>, point: Pos2| {
        harness.hover_at(point);
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        harness.run_steps(1);
        harness.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        harness.run_steps(2);
    };
    primary_click(&mut harness, second);

    harness.hover_at(third);
    harness.event(Event::ModifiersChanged(Modifiers::CTRL));
    harness.run_steps(1);
    harness.event(Event::PointerButton { pos: third, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::CTRL });
    harness.run_steps(1);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 1, "Ctrl+right-press must not select on mouse-down");
    // The harness advances 250 ms per frame, so two frames cross the 450 ms long-press threshold.
    harness.run_steps(2);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2, "Ctrl+right long-press selects after the hold threshold");
    harness.event(Event::PointerButton { pos: third, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::CTRL });
    harness.run_steps(2);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2, "release must not toggle the long-pressed item a second time");

    harness.hover_at(first);
    harness.event(Event::ModifiersChanged(Modifiers::SHIFT));
    harness.run_steps(1);
    harness.event(Event::PointerButton { pos: first, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::SHIFT });
    harness.run_steps(1);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2, "Shift+right-press must not select on mouse-down");
    harness.run_steps(2);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2, "Shift+right long-press selects the same replacement range as a secondary click");
    harness.event(Event::PointerButton { pos: first, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::SHIFT });
    harness.run_steps(2);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 2, "release must not reapply the long-pressed range");
}

#[test]
fn secondary_drag_cancels_long_press_without_starting_a_drag_or_changing_cursor() {
    let groups = vec![group("A", vec![item("a1", "Card 1", &[]), item("a2", "Card 2", &[]), item("a3", "Card 3", &[])])];
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), PresetUi::default());
    let selected = harness.get_by_label("Card 1").rect().center();
    let source = harness.get_by_label("Card 3").rect().center();

    harness.hover_at(selected);
    harness.run_steps(1);
    harness.event(Event::PointerButton { pos: selected, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    harness.run_steps(1);
    harness.event(Event::PointerButton { pos: selected, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    harness.run_steps(2);

    harness.hover_at(source);
    harness.run_steps(1);
    harness.event(Event::PointerButton { pos: source, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    harness.run_steps(1);
    let moved = source + vec2(18.0, 0.0);
    harness.event(Event::PointerMoved(moved));
    harness.run_steps(2);

    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 1, "moving while right-held cancels the pending selection");
    assert!(egui::DragAndDrop::payload::<AssetDrag>(&harness.ctx).is_none(), "right-button movement must never start an asset drag");
    assert_eq!(harness.output().platform_output.cursor_icon, egui::CursorIcon::Default, "right-button movement must not request a move or grabbing cursor");

    harness.event(Event::PointerButton { pos: moved, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    harness.run_steps(1);
    assert_eq!(harness.state().0.browser_selection[PANEL].len(), 1, "releasing a cancelled right-drag must not select the source");
}

#[test]
fn large_wrapped_list_uses_245px_content_width_plus_its_two_pixel_border() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("a1", "Large card 1", &[]), item("a2", "Large card 2", &[]), item("a3", "Large card 3", &[])])];
    let mut state = PresetUi::default();
    state.display_modes.insert(PANEL.to_owned(), Mode::LargeList);
    state.wrap_list.insert(PANEL.to_owned(), true);
    let harness = harness_with_state(groups, vec2(620.0, 520.0), state);

    let first = harness.get_by_label("Large card 1").rect();
    let second = harness.get_by_label("Large card 2").rect();
    let third = harness.get_by_label("Large card 3").rect();
    assert_eq!(first.height(), 34.0);
    assert_eq!(first.width(), 247.0);
    assert_eq!(second.width(), 247.0);
    assert_eq!(first.left(), second.left());
    assert!(second.top() > first.top());
    assert!(third.left() > first.left());
    assert_eq!(third.top(), first.top());
}

#[test]
fn unwrapped_list_modes_use_full_width_and_keep_one_item_per_row() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("a1", "Unwrapped card 1", &[]), item("a2", "Unwrapped card 2", &[])])];
    for mode in [Mode::SmallList, Mode::LargeList] {
        let mut state = PresetUi::default();
        state.display_modes.insert(PANEL.to_owned(), mode);
        state.wrap_list.insert(PANEL.to_owned(), false);
        let harness = harness_with_state(groups.clone(), vec2(520.0, 520.0), state);
        let first = harness.get_by_label("Unwrapped card 1").rect();
        let second = harness.get_by_label("Unwrapped card 2").rect();
        let header = harness.get_by_label("A").rect();
        assert!(first.width() > 400.0, "unwrapped {mode:?} should span the available row: {first:?}");
        assert!(
            first.right() <= header.right() + 0.5 && first.right() >= header.right() - 8.0,
            "unwrapped {mode:?} cards align with the header's visible right edge while retaining the ScrollArea scrollbar gutter: card={first:?}, header={header:?}"
        );
        assert!(first.left() > header.left(), "unwrapped {mode:?} cards retain their hierarchy inset");
        assert_eq!(first.left(), second.left());
        assert!(second.top() > first.top(), "unwrapped {mode:?} must keep one item per row");
    }
}

#[test]
fn text_only_wraps_at_180px_by_default_and_can_be_unwrapped() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("a1", "Text card 1", &[]), item("a2", "Text card 2", &[])])];
    let mut state = PresetUi::default();
    state.display_modes.insert(PANEL.to_owned(), Mode::TextOnly);
    state.wrap_list.insert(PANEL.to_owned(), true);
    let harness = harness_with_state(groups, vec2(520.0, 520.0), state);

    let first = harness.query_all_by_label("Text card 1").map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    let second = harness.query_all_by_label("Text card 2").map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    assert_eq!(first.width(), 180.0, "Text Only wrapped rows use the dedicated 180px width: {first:?}");
    assert!(second.left() > first.left(), "wrapped Text Only items occupy successive columns");
    assert_eq!(first.top(), second.top(), "wrapped Text Only items share a row when there is room");
    assert!(harness.state().0.wrap_list_enabled(PANEL), "Text Only participates in the shared list-mode preference");

    let mut unwrapped_state = PresetUi::default();
    unwrapped_state.display_modes.insert(PANEL.to_owned(), Mode::TextOnly);
    unwrapped_state.wrap_list.insert(PANEL.to_owned(), false);
    let unwrapped =
        harness_with_state(vec![group("A", vec![item("a1", "Text card 1", &[]), item("a2", "Text card 2", &[])])], vec2(520.0, 520.0), unwrapped_state);
    let first = unwrapped.query_all_by_label("Text card 1").map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    let second = unwrapped.query_all_by_label("Text card 2").map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    assert!(first.width() > 400.0, "unwrapped Text Only rows span the available width: {first:?}");
    assert_eq!(first.left(), second.left());
    assert!(second.top() > first.top());
}

#[test]
fn searching_for_a_child_group_keeps_its_parent_hierarchy_visible() {
    let groups = vec![
        group("Group A", vec![item("parent-card", "Parent card", &[])]),
        group("Group B", vec![item("child-card", "Child card", &[])]),
        group("Unrelated", vec![item("other-card", "Other card", &[])]),
    ];
    let mut state = PresetUi::default();
    state.search.insert(PANEL.to_owned(), "Group B".to_owned());
    state.layout.set_hierarchy_order(PANEL, "", vec![HierarchyOrderEntry::Group("Group A".into()), HierarchyOrderEntry::Group("Unrelated".into())]);
    state.layout.set_hierarchy_order(PANEL, "Group A", vec![HierarchyOrderEntry::Group("Group B".into()), HierarchyOrderEntry::Item("parent-card".into())]);
    state.layout.set_hierarchy_order(PANEL, "Group B", vec![HierarchyOrderEntry::Item("child-card".into())]);
    state.layout.set_hierarchy_order(PANEL, "Unrelated", vec![HierarchyOrderEntry::Item("other-card".into())]);

    let harness = harness_with_state(groups, vec2(520.0, 520.0), state);

    assert!(harness.query_by_label("Group A").is_some(), "the matching child must retain its parent header");
    assert!(harness.query_by_label("Group B").is_some(), "the matching child group remains visible");
    assert!(harness.query_by_label("Child card").is_some());
    assert!(harness.query_by_label("Parent card").is_none(), "ancestor cards should not be included unless they independently match");
    assert!(harness.query_by_label("Unrelated").is_none(), "unrelated groups should remain filtered out");
}

#[test]
fn inline_rename_editor_replaces_the_label_in_all_list_modes() {
    use crate::pickers::browser::inline_rename::ItemRenameState;
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("A", vec![item("a1", "Original label", &[])])];
    for mode in [Mode::TextOnly, Mode::SmallList, Mode::LargeList] {
        let mut state = PresetUi::default();
        state.display_modes.insert(PANEL.to_owned(), mode);
        state.item_renaming = Some(ItemRenameState {
            panel: PANEL.to_owned(),
            group: "A".to_owned(),
            group_path: Vec::new(),
            key: "a1".to_owned(),
            text: "Editing label".to_owned(),
            focused: false,
        });
        let harness = harness_with_state(groups.clone(), vec2(520.0, 520.0), state);
        assert!(
            harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Editing label")),
            "{mode:?} should paint the inline text editor's current value"
        );
        assert!(
            !harness.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Original label")),
            "{mode:?} should replace the old label while editing"
        );
    }
}

#[test]
fn double_clicking_a_group_starts_inline_rename_in_every_display_mode() {
    use crate::pickers::browser::inline_rename::InlineGroupRenameState;
    use crate::pickers::state::PickerDisplayMode as Mode;

    let groups = vec![group("Group A", vec![item("a1", "Card", &[])])];
    for mode in Mode::ALL {
        let mut state = PresetUi::default();
        state.display_modes.insert(PANEL.to_owned(), mode);
        let mut h = harness_with_state(groups.clone(), vec2(520.0, 520.0), state);
        h.run_steps(40);
        // The kittest harness advances in 250 ms frames; widen only its double-click threshold
        // so the two synthesized clicks represent one real user double-click.
        h.ctx.options_mut(|options| options.input_options.max_double_click_delay = 0.75);
        let point = h.get_by_label("Group A").rect().center();
        h.event(Event::PointerMoved(point));
        h.run_steps(1);
        h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(1);
        assert!(
            matches!(h.state().1.as_slice(), [BrowserAction::BeginInlineRenameGroup { group, group_path }] if group == "Group A" && group_path.is_empty()),
            "double-clicking a root group should begin inline rename in {mode:?}"
        );

        let mut editing = PresetUi::default();
        editing.display_modes.insert(PANEL.to_owned(), mode);
        editing.inline_group_renaming = Some(InlineGroupRenameState {
            panel: PANEL.to_owned(),
            group: "Group A".to_owned(),
            group_path: Vec::new(),
            text: "Editing group".to_owned(),
            focused: false,
        });
        let rendered = harness_with_state(groups.clone(), vec2(520.0, 520.0), editing);
        assert!(
            rendered.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Editing group")),
            "the inline group editor should render in {mode:?}"
        );
    }
}

#[test]
fn double_clicking_a_nested_asset_group_targets_its_own_group_identity() {
    let mut h = harness_with_state(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a());
    h.run_steps(40);
    h.ctx.options_mut(|options| options.input_options.max_double_click_delay = 0.75);
    let point =
        h.query_all_by_label("B").map(|node| node.rect()).find(|rect| rect.left() > 1.0).expect("the nested B folder header should be present").center();
    h.event(Event::PointerMoved(point));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(matches!(h.state().1.as_slice(), [BrowserAction::BeginInlineRenameGroup { group, group_path }] if group == "B" && group_path.is_empty()));
}

#[test]
fn text_only_elides_long_fixed_width_labels_without_losing_the_full_accessible_name() {
    use crate::pickers::state::PickerDisplayMode as Mode;

    let name = "A very long preset name that must be elided rather than painted over adjacent controls";
    let groups = vec![group("A", vec![item("long", name, &[])])];
    let mut state = PresetUi::default();
    state.display_modes.insert(PANEL.to_owned(), Mode::TextOnly);
    let mut harness = harness_with_state(groups, vec2(520.0, 520.0), state);

    let row = harness.query_all_by_label(name).map(|node| node.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    let label = harness.query_all_by_label(name).map(|node| node.rect()).min_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    assert!(label.width() < row.width(), "the label is width-constrained within its full-width row: {label:?} vs {row:?}");
    harness.hover_at(label.center());
    harness.run_steps(3);
    assert!(harness.query_all_by_label(name).next().is_some(), "the full preset name remains available to accessibility and hover help");
}
