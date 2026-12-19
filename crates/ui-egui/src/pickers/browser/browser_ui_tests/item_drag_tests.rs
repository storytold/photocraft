use super::*;

#[test]
fn actual_list_row_drag_commits_before_and_after_positions() {
    for (after, expected_index) in [(false, 0), (true, 1)] {
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), PresetUi::default(), true);
        let source = h.get_by_label("A card 1").rect().center();
        let target_row = h.get_by_label("A card 2").rect();
        let target = pos2(target_row.center().x, target_row.center().y + if after { 1.0 } else { -1.0 });

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().2, [("A".into(), "a1".into(), "A".into(), expected_index)], "list after={after}, target={target_row:?}");
    }
}

#[test]
fn actual_list_drag_moves_the_entire_selected_item_set() {
    for list in [true, false] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::item("A", "a1"), false);
        initial.select_browser_node(PANEL, PickerId::item("A", "a2"), true);
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A card 1").rect().center();
        let target_row = h.get_by_label("B card 1").rect();
        let target = if list { pos2(target_row.center().x, target_row.top() + 2.0) } else { pos2(target_row.left() + 2.0, target_row.center().y) };

        pointer_drag(&mut h, source, target);

        let mut moved: Vec<_> = h.state().2.iter().map(|(_, key, group, _)| (key.as_str(), group.as_str())).collect();
        moved.sort_unstable();
        assert_eq!(moved, [("a1", "B"), ("a2", "B")], "list layout={list}");
        assert_eq!(
            h.state().2.iter().map(|(_, key, _, _)| key.as_str()).collect::<Vec<_>>(),
            ["a1", "a2"],
            "simulated insertion indices must advance with the selected nodes in list={list}"
        );
        assert_eq!(
            h.state().2.iter().map(|(_, _, _, index)| *index).collect::<Vec<_>>(),
            [0, 1],
            "domain insertion indices must preserve selection order in list={list}"
        );
        let destination = &h.state().0.layout.hierarchy_order[PANEL]["B"];
        let moved_a1 = destination.iter().position(|entry| *entry == HierarchyOrderEntry::Item("a1".into())).unwrap();
        let moved_a2 = destination.iter().position(|entry| *entry == HierarchyOrderEntry::Item("a2".into())).unwrap();
        let target = destination.iter().position(|entry| *entry == HierarchyOrderEntry::Item("b1".into())).unwrap();
        assert!(moved_a1 < moved_a2 && moved_a2 < target, "selection order must be retained in list={list}: {destination:?}");
    }
}

#[test]
fn actual_multi_card_drag_preserves_selection_order_for_every_drop_region() {
    for list in [false, true] {
        for (region, expected_order, expected_callbacks) in [
            ("before", vec!["a1", "a2", "b1", "b2"], vec![("a1", 0), ("a2", 1)]),
            ("after", vec!["b1", "a1", "a2", "b2"], vec![("a2", 1), ("a1", 1)]),
            ("prepend", vec!["a1", "a2", "b1", "b2"], vec![("a2", 0), ("a1", 0)]),
            ("append", vec!["b1", "b2"], vec![]),
        ] {
            let mut initial = PresetUi::default();
            initial.select_browser_node(PANEL, PickerId::item("A", "a1"), false);
            initial.select_browser_node(PANEL, PickerId::item("A", "a2"), true);
            let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), initial, list);
            let source = h.get_by_label("A card 1").rect().center();
            let target = match region {
                "before" | "after" => {
                    let rect = h.get_by_label("B card 1").rect();
                    if list {
                        pos2(rect.center().x, rect.center().y + if region == "before" { -1.0 } else { 1.0 })
                    } else {
                        pos2(if region == "before" { rect.left() + 2.0 } else { rect.right() - 2.0 }, rect.center().y)
                    }
                }
                "prepend" => h.get_by_label("B").rect().center(),
                "append" => {
                    let last = h.get_by_label("C card 1").rect();
                    pos2(last.center().x, last.bottom() + 10.0)
                }
                _ => {
                    assert!(["before", "after", "prepend", "append"].contains(&region), "unexpected drop region: {region}");
                    Pos2::ZERO
                }
            };

            pointer_drag(&mut h, source, target);

            let actual_order: Vec<_> = h.state().0.layout.hierarchy_order[PANEL]["B"]
                .iter()
                .filter_map(|entry| match entry {
                    HierarchyOrderEntry::Item(key) => Some(key.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(actual_order, expected_order, "region={region}, list={list}");
            assert_eq!(
                h.state().2.iter().map(|(_, key, _, index)| (key.as_str(), *index)).collect::<Vec<_>>(),
                expected_callbacks,
                "domain callback order and indices for region={region}, list={list}"
            );
            if region == "append" {
                assert_eq!(
                    h.state().0.layout.hierarchy_order[PANEL][""],
                    [
                        HierarchyOrderEntry::Group("A".into()),
                        HierarchyOrderEntry::Group("B".into()),
                        HierarchyOrderEntry::Group("C".into()),
                        HierarchyOrderEntry::RootItem { group: "A".into(), key: "a1".into() },
                        HierarchyOrderEntry::RootItem { group: "A".into(), key: "a2".into() },
                    ],
                    "root append must retain the selected card order in list={list}"
                );
            }
        }
    }
}

#[test]
fn actual_multi_card_same_group_reorder_uses_indices_after_prior_selected_moves() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::item("A", "a1"), false);
        initial.select_browser_node(PANEL, PickerId::item("A", "a2"), true);
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A card 1").rect().center();
        let target_row = h.get_by_label("A card 3").rect();
        let target = if list { pos2(target_row.center().x, target_row.bottom() - 2.0) } else { pos2(target_row.right() - 2.0, target_row.center().y) };

        pointer_drag(&mut h, source, target);

        let actual: Vec<_> = h.state().0.layout.hierarchy_order[PANEL]["A"]
            .iter()
            .filter_map(|entry| match entry {
                HierarchyOrderEntry::Item(key) => Some(key.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(actual, ["a3", "a1", "a2"], "same-container reorder in list={list}");
        assert_eq!(
            h.state().2.iter().map(|(_, key, _, index)| (key.as_str(), *index)).collect::<Vec<_>>(),
            [("a2", 2), ("a1", 1)],
            "same-container domain indices in list={list}"
        );
    }
}
