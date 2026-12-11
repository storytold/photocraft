use super::*;

#[test]
fn actual_group_drag_moves_all_selected_groups_together() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::group("A"), false);
        initial.select_browser_node(PANEL, PickerId::group("B"), true);
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert_eq!(
            h.state().0.layout.hierarchy_order[PANEL]["C"],
            [HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Group("B".into()), HierarchyOrderEntry::Item("c1".into())],
            "group selection order must be retained in list={list}"
        );
        assert_eq!(h.state().2, Vec::<(String, String, String, usize)>::new());
    }
}

#[test]
fn actual_group_drag_moves_a_mixed_group_and_card_selection() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::group("A"), false);
        initial.select_browser_node(PANEL, PickerId::item("B", "b1"), true);
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert_eq!(
            h.state().0.layout.hierarchy_order[PANEL]["C"],
            [HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Item("b1".into()), HierarchyOrderEntry::Item("c1".into())],
            "mixed selection order must be retained in list={list}"
        );
        assert!(
            h.state().0.browser_node_selected(PANEL, &PickerId::group("A")),
            "dragging an already-selected group must preserve its selection in list={list}"
        );
        assert!(
            h.state().0.browser_node_selected(PANEL, &PickerId::item("B", "b1")),
            "dragging an already-selected group must preserve the selected card in list={list}"
        );
        assert_eq!(h.state().2, [("B".into(), "b1".into(), "C".into(), 0)]);
    }
}

#[test]
fn actual_card_drag_moves_a_mixed_card_and_group_selection() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::group("A"), false);
        initial.select_browser_node(PANEL, PickerId::item("B", "b1"), true);
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("B card 1").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert_eq!(
            h.state().0.layout.hierarchy_order[PANEL]["C"],
            [HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Item("b1".into()), HierarchyOrderEntry::Item("c1".into())],
            "mixed selection order must be independent of the dragged node type in list={list}"
        );
        assert!(
            h.state().0.browser_node_selected(PANEL, &PickerId::group("A")),
            "dragging an already-selected card must preserve the selected group in list={list}"
        );
        assert!(
            h.state().0.browser_node_selected(PANEL, &PickerId::item("B", "b1")),
            "dragging an already-selected card must preserve its selection in list={list}"
        );
        assert_eq!(h.state().2, [("B".into(), "b1".into(), "C".into(), 0)]);
    }
}

#[test]
fn actual_shared_picker_passes_the_complete_mixed_selection_to_its_commit_function() {
    let mut initial = PresetUi::default();
    initial.select_browser_node(PANEL, PickerId::group("A"), false);
    initial.select_browser_node(PANEL, PickerId::item("B", "b1"), true);
    let mut h = harness_with_intent_capture(nested_group_tree(), vec2(520.0, 900.0), initial, false);
    assert!(h.state().0.browser_node_selected(PANEL, &PickerId::group("A")));
    assert!(h.state().0.browser_node_selected(PANEL, &PickerId::item("B", "b1")));
    let source = h.get_by_label("A").rect().center();
    let target = h.get_by_label("C").rect().center();

    pointer_drag(&mut h, source, target);

    assert_eq!(h.state().1.len(), 1);
    assert_eq!(h.state().1[0].source, PickerId::group("A"));
    assert_eq!(h.state().1[0].selection, [PickerId::group("A"), PickerId::item("B", "b1")]);
    assert_eq!(h.state().1[0].position, crate::pickers::browser::path_identity_model::DropPosition::PrependTo { group: PickerId::group("C") });
}

#[test]
fn actual_open_empty_group_header_bottom_half_drops_into_the_group() {
    for list in [false, true] {
        let mut h = harness_with_state_layout(
            vec![group("A", Vec::new()), group("B", Vec::new()), group("C", Vec::new())],
            vec2(520.0, 900.0),
            PresetUi::default(),
            list,
        );
        let source = h.get_by_label("A").rect().center();
        let target_header = h.get_by_label("C").rect();
        let target = pos2(target_header.center().x, target_header.center().y + target_header.height() * 0.25);

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().0.layout.hierarchy_order[PANEL][""], [HierarchyOrderEntry::Group("B".into()), HierarchyOrderEntry::Group("C".into())]);
        assert_eq!(
            h.state().0.layout.hierarchy_order[PANEL]["C"],
            [HierarchyOrderEntry::Group("A".into())],
            "the lower half of an open empty group header also drops into it in list={list}"
        );
        assert_eq!(h.state().0.layout.parent_of(PANEL, "A"), Some("C"), "A becomes a child of C in list={list}");
    }
}

#[test]
fn actual_closed_group_header_bottom_half_keeps_the_sibling_after_target() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.layout.expanded_groups.insert(format!("{PANEL}/A"));
        initial.layout.expanded_groups.insert(format!("{PANEL}/C"));
        let mut h = harness_with_state_layout(vec![group("A", Vec::new()), group("B", Vec::new()), group("C", Vec::new())], vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A").rect().center();
        let target_header = h.get_by_label("B").rect();
        let target = pos2(target_header.center().x, target_header.bottom() - 2.0);

        pointer_drag(&mut h, source, target);

        assert_eq!(
            h.state().0.layout.hierarchy_order[PANEL][""],
            [HierarchyOrderEntry::Group("B".into()), HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Group("C".into())],
            "a closed group's lower header half remains a sibling-after target in list={list}"
        );
        assert_eq!(h.state().0.layout.parent_of(PANEL, "A"), None);
    }
}

#[test]
fn actual_unselected_drag_source_does_not_expand_to_other_selected_nodes() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::group("A"), false);
        let mut h = harness_with_intent_capture(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("B card 1").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().1.len(), 1, "list={list}");
        assert_eq!(h.state().1[0].source, PickerId::item("B", "b1"), "list={list}");
        assert!(h.state().1[0].selection.is_empty(), "an unselected source must use single-node fallback in list={list}");
    }
}

#[test]
fn actual_selected_ancestor_moves_once_when_a_selected_descendant_is_dragged() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::group("A"), false);
        initial.select_browser_node(PANEL, PickerId::item("A", "a1"), true);
        let mut h = harness_with_intent_capture(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A card 1").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().1.len(), 1, "list={list}");
        assert_eq!(h.state().1[0].source, PickerId::item("A", "a1"), "the pointer identity remains the dragged card in list={list}");
        assert_eq!(h.state().1[0].selection, [PickerId::group("A")], "the selected ancestor subsumes its descendant in list={list}");
    }
}

#[test]
fn actual_invalid_member_rejects_the_entire_multi_node_move_before_commit() {
    for list in [false, true] {
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::group("A"), false);
        initial.select_browser_node(PANEL, PickerId::group("C"), true);
        let mut h = harness_with_intent_capture(nested_group_tree(), vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("A").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert!(h.state().1.is_empty(), "the selected destination group makes the whole selection invalid in list={list}");
        assert_eq!(h.state().0.layout.parent_of(PANEL, "A"), None, "no valid subset may be moved in list={list}");
        assert_eq!(h.state().0.layout.parent_of(PANEL, "C"), None, "the invalid selected node remains at root in list={list}");
    }
}

#[test]
fn actual_multiple_group_drag_uses_before_after_prepend_and_append_targets() {
    use crate::pickers::browser::path_identity_model::{ContainerId, DropPosition};

    for list in [false, true] {
        for (region, expected) in [
            ("before", DropPosition::Before { target: PickerId::group("D") }),
            ("shared_boundary", DropPosition::Before { target: PickerId::group("D") }),
            ("prepend", DropPosition::PrependTo { group: PickerId::group("C") }),
            ("append", DropPosition::AppendTo { container: ContainerId::Root }),
        ] {
            let mut initial = PresetUi::default();
            initial.select_browser_node(PANEL, PickerId::group("A"), false);
            initial.select_browser_node(PANEL, PickerId::group("B"), true);
            let groups = vec![group("A", Vec::new()), group("B", Vec::new()), group("C", Vec::new()), group("D", Vec::new())];
            let mut h = harness_with_intent_capture(groups, vec2(520.0, 900.0), initial, list);
            let source = h.get_by_label("A").rect().center();
            let target = match region {
                "before" | "shared_boundary" => {
                    let lower = h.get_by_label("D").rect();
                    pos2(lower.center().x, lower.top() + if region == "before" { -1.0 } else { -5.0 })
                }
                "prepend" => h.get_by_label("C").rect().center(),
                "append" => {
                    let last = h.get_by_label("D").rect();
                    pos2(last.center().x, last.bottom() + 10.0)
                }
                _ => {
                    assert!(["before", "after", "prepend", "append"].contains(&region), "unexpected drop region: {region}");
                    Pos2::ZERO
                }
            };

            pointer_drag(&mut h, source, target);

            assert_eq!(h.state().1.len(), 1, "region={region}, list={list}");
            assert_eq!(h.state().1[0].source, PickerId::group("A"), "region={region}, list={list}");
            assert_eq!(h.state().1[0].selection, [PickerId::group("A"), PickerId::group("B")], "region={region}, list={list}");
            assert_eq!(h.state().1[0].position, expected, "region={region}, list={list}");
        }
    }
}

#[test]
fn actual_mixed_group_and_card_selection_uses_every_drop_position_from_either_source_type() {
    use crate::pickers::browser::path_identity_model::{ContainerId, DropPosition};

    for list in [false, true] {
        for source_kind in ["group", "card"] {
            for (region, expected) in [
                ("before", DropPosition::Before { target: PickerId::group("D") }),
                ("shared_boundary", DropPosition::Before { target: PickerId::group("D") }),
                ("prepend", DropPosition::PrependTo { group: PickerId::group("C") }),
                ("append", DropPosition::AppendTo { container: ContainerId::Root }),
            ] {
                let mut initial = PresetUi::default();
                initial.select_browser_node(PANEL, PickerId::group("A"), false);
                initial.select_browser_node(PANEL, PickerId::item("B", "b1"), true);
                let groups = vec![group("A", Vec::new()), group("B", vec![item("b1", "B card 1", &[])]), group("C", Vec::new()), group("D", Vec::new())];
                let mut h = harness_with_intent_capture(groups, vec2(520.0, 900.0), initial, list);
                let source = if source_kind == "group" { h.get_by_label("A").rect().center() } else { h.get_by_label("B card 1").rect().center() };
                let target = match region {
                    "before" | "shared_boundary" => {
                        let lower = h.get_by_label("D").rect();
                        pos2(lower.center().x, lower.top() + if region == "before" { -1.0 } else { -5.0 })
                    }
                    "prepend" => h.get_by_label("C").rect().center(),
                    "append" => {
                        let last = h.get_by_label("D").rect();
                        pos2(last.center().x, last.bottom() + 10.0)
                    }
                    _ => {
                        assert!(["before", "after", "prepend", "append"].contains(&region), "unexpected drop region: {region}");
                        Pos2::ZERO
                    }
                };

                pointer_drag(&mut h, source, target);

                assert_eq!(h.state().1.len(), 1, "source={source_kind}, region={region}, list={list}");
                let intent = &h.state().1[0];
                assert_eq!(
                    intent.source,
                    if source_kind == "group" { PickerId::group("A") } else { PickerId::item("B", "b1") },
                    "source identity for source={source_kind}, region={region}, list={list}"
                );
                assert_eq!(
                    intent.selection,
                    [PickerId::group("A"), PickerId::item("B", "b1")],
                    "selection order for source={source_kind}, region={region}, list={list}"
                );
                assert_eq!(intent.position, expected, "destination for source={source_kind}, region={region}, list={list}");
            }
        }
    }
}

#[test]
fn actual_group_drop_on_a_card_uses_the_cards_owned_before_area() {
    use crate::pickers::browser::path_identity_model::DropPosition;

    for list in [false, true] {
        let groups = vec![group("A", Vec::new()), group("B", vec![item("b1", "B card 1", &[]), item("b2", "B card 2", &[])]), group("C", Vec::new())];
        let mut h = harness_with_intent_capture(groups, vec2(520.0, 900.0), PresetUi::default(), list);
        let source = h.get_by_label("A").rect().center();
        let card = h.get_by_label("B card 1").rect();
        let target = if list { pos2(card.center().x, card.top() + 1.0) } else { pos2(card.left() + 1.0, card.center().y) };

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().1.len(), 1, "list={list}");
        assert_eq!(h.state().1[0].position, DropPosition::Before { target: PickerId::item("B", "b1") }, "list={list}");
    }
}

#[test]
fn actual_parent_to_first_child_group_boundary_is_owned_by_the_child_header() {
    use crate::pickers::browser::path_identity_model::DropPosition;

    for list in [false, true] {
        let mut h = harness_with_intent_capture(nested_group_tree(), vec2(520.0, 900.0), with_b_nested_in_a(), list);
        let source = h.get_by_label("C").rect().center();
        let child_header = last_group_headers(&h.ctx, PANEL).into_iter().find(|(name, _)| name == "B").map(|(_, rect)| rect).unwrap();
        let target = pos2(child_header.center().x, child_header.top() - 2.0);

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().1.len(), 1, "list={list}");
        assert_eq!(h.state().1[0].position, DropPosition::Before { target: PickerId::group("B") }, "list={list}");
    }
}

#[test]
fn actual_unsupported_path_selection_is_rejected_before_any_item_callback() {
    for list in [false, true] {
        let groups = vec![
            group("A", vec![item("folder-card", "Folder card", &["Folder"])]),
            group("B", vec![item("b1", "B card 1", &[])]),
            group("C", vec![item("c1", "C card 1", &[])]),
        ];
        let mut initial = PresetUi::default();
        initial.select_browser_node(PANEL, PickerId::item_in_path(["A", "Folder"], "folder-card"), false);
        initial.select_browser_node(PANEL, PickerId::item("B", "b1"), true);
        let mut h = harness_with_state_layout(groups, vec2(520.0, 900.0), initial, list);
        let source = h.get_by_label("Folder card").rect().center();
        let target = h.get_by_label("C").rect().center();

        pointer_drag(&mut h, source, target);

        assert!(h.state().2.is_empty(), "unsupported path-aware multi-move must not partially call item callbacks in list={list}");
    }
}

#[test]
fn actual_group_drag_onto_a_list_row_uses_the_rows_vertical_insertion_edge() {
    for (after, expected_order) in [
        (
            false,
            vec![
                HierarchyOrderEntry::Group("B".into()),
                HierarchyOrderEntry::Item("a1".into()),
                HierarchyOrderEntry::Item("a2".into()),
                HierarchyOrderEntry::Item("a3".into()),
            ],
        ),
        (
            true,
            vec![
                HierarchyOrderEntry::Item("a1".into()),
                HierarchyOrderEntry::Group("B".into()),
                HierarchyOrderEntry::Item("a2".into()),
                HierarchyOrderEntry::Item("a3".into()),
            ],
        ),
    ] {
        let mut h = harness_with_state_layout(nested_group_tree(), vec2(520.0, 900.0), PresetUi::default(), true);
        let source = h.get_by_label("B").rect().center();
        let target_row = h.get_by_label("A card 1").rect();
        let target = pos2(target_row.center().x, if after { target_row.bottom() - 2.0 } else { target_row.top() + 2.0 });

        pointer_drag(&mut h, source, target);

        assert_eq!(h.state().0.layout.parent_of(PANEL, "B"), Some("A"));
        assert_eq!(h.state().0.layout.hierarchy_order[PANEL]["A"], expected_order, "list after={after}");
    }
}
