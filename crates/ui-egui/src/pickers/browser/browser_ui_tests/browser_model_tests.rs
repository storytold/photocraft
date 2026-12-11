use super::*;

mod item_batch_tests {
    use super::{BrowserAction, GroupView, ItemView, advance_item_rename, begin_item_rename, delete_item_actions, item_context_targets, move_item_actions};
    use crate::pickers::state::PresetUi;

    #[test]
    fn item_context_actions_target_the_selected_cards_and_keep_single_card_fallback() {
        let clicked_group = GroupView { label: String::new(), name: "A".into(), root_only: false, items: Vec::new() };
        let clicked = ItemView { key: "one".into(), name: "One".into(), group_path: Vec::new() };
        let selected = vec![
            ("A".to_owned(), clicked.clone()),
            ("B".to_owned(), ItemView { key: "two".into(), name: "Two".into(), group_path: vec!["Folder".into()] }),
            ("C".to_owned(), ItemView { key: "three".into(), name: "Three".into(), group_path: Vec::new() }),
        ];

        let targets = item_context_targets(&clicked, &clicked_group, &selected);
        assert_eq!(targets.len(), 3);
        assert!(matches!(delete_item_actions(&targets).as_slice(), [
            BrowserAction::DeleteItem { group: a, key: one, .. },
            BrowserAction::DeleteItem { group: b, key: two, group_path, .. },
            BrowserAction::DeleteItem { group: c, key: three, .. },
        ] if a == "A" && one == "one" && b == "B" && two == "two" && group_path == &["Folder".to_owned()] && c == "C" && three == "three"));

        let moves = move_item_actions(&targets, "B");
        assert!(matches!(moves.as_slice(), [BrowserAction::Move(one, target), BrowserAction::Move(three, target_again)]
            if one == "one" && three == "three" && target == "B" && target_again == "B"));

        let unselected = ItemView { key: "outside".into(), name: "Outside".into(), group_path: Vec::new() };
        let fallback = item_context_targets(&unselected, &clicked_group, &selected);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].1.key, "outside");
    }

    #[test]
    fn multi_rename_processes_one_selected_item_after_another() {
        let targets = vec![
            ("A".into(), ItemView { key: "first".into(), name: "First".into(), group_path: Vec::new() }),
            ("B".into(), ItemView { key: "second".into(), name: "Second".into(), group_path: vec!["Folder".into()] }),
            ("C".into(), ItemView { key: "third".into(), name: "Third".into(), group_path: Vec::new() }),
        ];
        let mut state = PresetUi::default();
        begin_item_rename(&mut state, "panel", &targets);
        assert_eq!(state.item_renaming.as_ref().map(|rename| rename.key.as_str()), Some("first"));
        assert_eq!(state.item_rename_queue.iter().map(|rename| rename.key.as_str()).collect::<Vec<_>>(), ["second", "third"]);

        state.item_renaming = None; // the first inline editor was committed or cancelled
        advance_item_rename(&mut state, "panel");
        assert_eq!(
            state.item_renaming.as_ref().map(|rename| (rename.key.as_str(), rename.group.as_str(), rename.group_path.as_slice())),
            Some(("second", "B", &["Folder".to_owned()][..]))
        );

        state.item_renaming = None;
        advance_item_rename(&mut state, "panel");
        assert_eq!(state.item_renaming.as_ref().map(|rename| rename.key.as_str()), Some("third"));
        assert!(state.item_rename_queue.is_empty());
    }

    mod browser_drag_ghost_tests {
        use crate::pickers::browser::browser_interaction::{browser_drag_ghost_position, clamp_drag_ghost};
        use egui::{Rect, pos2, vec2};

        #[test]
        fn pointer_leaving_the_window_returns_the_ghost_to_its_exact_pickup_bounds() {
            let origin = Rect::from_min_size(pos2(12.0, 18.0), vec2(80.0, 40.0));
            let picker = Rect::from_min_size(pos2(20.0, 30.0), vec2(200.0, 120.0));
            assert_eq!(browser_drag_ghost_position(None, origin, vec2(15.0, 10.0), picker), origin);
        }

        #[test]
        fn pointer_outside_the_picker_shell_follows_cursor_with_original_pickup_offset() {
            let origin = Rect::from_min_size(pos2(30.0, 45.0), vec2(80.0, 40.0));
            let picker = Rect::from_min_size(pos2(20.0, 30.0), vec2(200.0, 120.0));
            let expected = Rect::from_min_size(pos2(85.0, 160.0), origin.size());
            assert_eq!(browser_drag_ghost_position(Some(pos2(100.0, 170.0)), origin, vec2(15.0, 10.0), picker), expected);
        }

        #[test]
        fn ghost_stays_fully_inside_browser_window_when_pointer_reaches_its_edges() {
            let origin = Rect::from_min_size(pos2(30.0, 45.0), vec2(80.0, 40.0));
            let picker = Rect::from_min_size(pos2(20.0, 30.0), vec2(200.0, 120.0));
            let expected = Rect::from_min_size(pos2(140.0, 110.0), vec2(80.0, 40.0));
            assert_eq!(browser_drag_ghost_position(Some(pos2(215.0, 145.0)), origin, vec2(15.0, 10.0), picker), expected);
        }

        #[test]
        fn dragged_cards_and_groups_press_against_each_window_edge() {
            let window = Rect::from_min_size(pos2(20.0, 30.0), vec2(200.0, 120.0));
            let ghost = Rect::from_min_size(pos2(-15.0, 130.0), vec2(80.0, 40.0));
            assert_eq!(clamp_drag_ghost(ghost, window), Rect::from_min_size(pos2(20.0, 110.0), vec2(80.0, 40.0)));
        }

        #[test]
        fn oversized_drag_ghosts_anchor_to_the_window_origin() {
            let window = Rect::from_min_size(pos2(20.0, 30.0), vec2(80.0, 40.0));
            let ghost = Rect::from_min_size(pos2(-15.0, -15.0), vec2(100.0, 60.0));
            assert_eq!(clamp_drag_ghost(ghost, window), Rect::from_min_size(pos2(20.0, 30.0), vec2(100.0, 60.0)));
        }
    }

    mod selected_drag_nodes_tests {
        use std::collections::BTreeMap;

        use crate::pickers::browser::asset_browser::selected_drag_nodes;
        use crate::pickers::browser::hierarchy_utils::plan_hierarchy_item_moves;
        use crate::pickers::browser::identity::PickerNodeIdentity;
        use crate::pickers::browser::path_identity_model::{DropPosition, HierarchyNode, PickerBrowserHierarchy, PickerId};
        use crate::pickers::state::PresetUi;

        #[test]
        fn selected_ancestor_subsumes_descendants_and_keeps_independent_nodes_in_visible_order() {
            let hierarchy = PickerBrowserHierarchy::new(vec![
                HierarchyNode::group("A", vec![HierarchyNode::item("a1"), HierarchyNode::group("Nested", vec![HierarchyNode::item("nested-card")])]),
                HierarchyNode::group("B", vec![HierarchyNode::item("b1")]),
            ])
            .unwrap();
            let visible = ["A", "a1", "Nested", "nested-card", "B", "b1"].map(PickerId::from);
            let mut state = PresetUi::default();
            for (index, id) in ["A", "a1", "Nested", "nested-card", "b1"].into_iter().map(PickerId::from).enumerate() {
                state.select_browser_node("panel", id, index != 0);
            }

            assert_eq!(selected_drag_nodes(&state, "panel", &visible, &PickerId::from("a1"), &hierarchy), [PickerId::from("A"), PickerId::from("b1")]);
        }

        #[test]
        fn dragging_an_unselected_node_does_not_move_the_other_selected_nodes() {
            let hierarchy = PickerBrowserHierarchy::new(vec![HierarchyNode::group("A", vec![HierarchyNode::item("a1")])]).unwrap();
            let mut state = PresetUi::default();
            state.select_browser_node("panel", PickerId::from("A"), false);

            assert!(selected_drag_nodes(&state, "panel", &[PickerId::from("A"), PickerId::from("a1")], &PickerId::from("a1"), &hierarchy).is_empty());
        }

        #[test]
        fn item_callback_indices_follow_prior_selected_moves_for_every_insertion_position() {
            let hierarchy = PickerBrowserHierarchy::new(vec![
                HierarchyNode::group(
                    PickerId::group("A"),
                    vec![
                        HierarchyNode::item(PickerId::item("A", "a1")),
                        HierarchyNode::item(PickerId::item("A", "a2")),
                        HierarchyNode::item(PickerId::item("A", "a3")),
                    ],
                ),
                HierarchyNode::group(
                    PickerId::group("B"),
                    vec![HierarchyNode::item(PickerId::item("B", "b1")), HierarchyNode::item(PickerId::item("B", "b2"))],
                ),
            ])
            .unwrap();
            let identities = BTreeMap::from([
                (PickerId::group("A"), PickerNodeIdentity::Group("A".into())),
                (PickerId::item("A", "a1"), PickerNodeIdentity::Item { group: "A".into(), key: "a1".into() }),
                (PickerId::item("A", "a2"), PickerNodeIdentity::Item { group: "A".into(), key: "a2".into() }),
                (PickerId::item("A", "a3"), PickerNodeIdentity::Item { group: "A".into(), key: "a3".into() }),
                (PickerId::group("B"), PickerNodeIdentity::Group("B".into())),
                (PickerId::item("B", "b1"), PickerNodeIdentity::Item { group: "B".into(), key: "b1".into() }),
                (PickerId::item("B", "b2"), PickerNodeIdentity::Item { group: "B".into(), key: "b2".into() }),
            ]);
            let sources = [PickerId::item("A", "a1"), PickerId::item("A", "a2")];
            let cases = [
                (DropPosition::Before { target: PickerId::item("B", "b1") }, vec![("a1", 0), ("a2", 1)]),
                (DropPosition::After { target: PickerId::item("B", "b1") }, vec![("a2", 1), ("a1", 1)]),
                (DropPosition::PrependTo { group: PickerId::group("B") }, vec![("a2", 0), ("a1", 0)]),
                (
                    DropPosition::AppendTo { container: crate::pickers::browser::path_identity_model::ContainerId::Group(PickerId::group("B")) },
                    vec![("a1", 2), ("a2", 3)],
                ),
                (DropPosition::After { target: PickerId::item("A", "a3") }, vec![("a2", 2), ("a1", 1)]),
            ];

            for (position, expected) in cases {
                let actual = plan_hierarchy_item_moves(&hierarchy, &sources, &position, &identities, None).unwrap();
                assert_eq!(actual.iter().map(|(_, key, _, index)| (key.as_str(), *index)).collect::<Vec<_>>(), expected, "position={position:?}");
            }
        }
    }
}
mod selected_delete_tests {
    use super::{BrowserAction, BrowserDeleteContext, PickerNodeIdentity, replace_selected_delete_actions, selected_delete_actions};
    use crate::pickers::browser::path_identity_model::{HierarchyNode as HNode, PickerBrowserHierarchy, PickerId};
    use crate::pickers::state::PresetUi;
    use std::collections::{BTreeMap, BTreeSet};

    fn fixture() -> (PickerBrowserHierarchy, BTreeMap<PickerId, PickerNodeIdentity>) {
        let a = PickerId::group("A");
        let a_card = PickerId::item("A", "a1");
        let b = PickerId::group("B");
        let b_card = PickerId::item("B", "b1");
        let c = PickerId::group("C");
        let hierarchy = PickerBrowserHierarchy::new(vec![
            HNode::group(a.clone(), vec![HNode::item(a_card.clone())]),
            HNode::group(b.clone(), vec![HNode::item(b_card.clone())]),
            HNode::group(c.clone(), vec![]),
        ])
        .unwrap();
        let identities = BTreeMap::from([
            (a.clone(), PickerNodeIdentity::Group("A".into())),
            (a_card.clone(), PickerNodeIdentity::Item { group: "A".into(), key: "a1".into() }),
            (b.clone(), PickerNodeIdentity::Group("B".into())),
            (b_card.clone(), PickerNodeIdentity::Item { group: "B".into(), key: "b1".into() }),
            (c.clone(), PickerNodeIdentity::Group("C".into())),
        ]);
        (hierarchy, identities)
    }

    #[test]
    fn mixed_selection_deletes_groups_and_cards_in_visual_order() {
        let (hierarchy, identities) = fixture();
        let selected = BTreeSet::from([PickerId::group("A"), PickerId::item("B", "b1"), PickerId::group("C")]);
        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };
        let actions = selected_delete_actions(&selected, &PickerId::group("A"), &context);
        assert!(matches!(actions.as_deref(), Some([
        BrowserAction::DeleteGroup(a),
        BrowserAction::DeleteItem { group, key, .. },
        BrowserAction::DeleteGroup(c),
    ]) if a == "A" && group == "B" && key == "b1" && c == "C"));
    }

    #[test]
    fn selected_group_subsumes_its_selected_descendant_and_unselected_click_falls_back() {
        let (hierarchy, identities) = fixture();
        let selected = BTreeSet::from([PickerId::group("A"), PickerId::item("A", "a1")]);
        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };
        let actions = selected_delete_actions(&selected, &PickerId::item("A", "a1"), &context);
        assert!(matches!(actions.as_deref(), Some([BrowserAction::DeleteGroup(group)]) if group == "A"));
        assert!(selected_delete_actions(&selected, &PickerId::group("B"), &context).is_none());
    }

    #[test]
    fn nested_folder_deletion_subsumes_selected_nested_folders_and_folder_items() {
        let root = PickerId::group("A");
        let folder = PickerId::group_path(["A"], "Folder");
        let nested = PickerId::group_path(["A", "Folder"], "Nested");
        let folder_item = PickerId::item_in_path(["A", "Folder", "Nested"], "nested-card");
        let root_item = PickerId::item("A", "root-card");
        let hierarchy = PickerBrowserHierarchy::new(vec![HNode::group(
            root.clone(),
            vec![HNode::group(folder.clone(), vec![HNode::group(nested.clone(), vec![HNode::item(folder_item.clone())])]), HNode::item(root_item.clone())],
        )])
        .unwrap();
        let identities = BTreeMap::from([
            (root.clone(), PickerNodeIdentity::Group("A".into())),
            (folder.clone(), PickerNodeIdentity::Folder { group: "A".into(), path: vec!["Folder".into()] }),
            (nested.clone(), PickerNodeIdentity::Folder { group: "A".into(), path: vec!["Folder".into(), "Nested".into()] }),
            (
                folder_item.clone(),
                PickerNodeIdentity::FolderItem { group: "A".into(), path: vec!["Folder".into(), "Nested".into()], key: "nested-card".into() },
            ),
            (root_item.clone(), PickerNodeIdentity::Item { group: "A".into(), key: "root-card".into() }),
        ]);
        let selected = BTreeSet::from([folder.clone(), nested, folder_item.clone()]);
        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };
        let actions = selected_delete_actions(&selected, &folder, &context);
        assert!(matches!(actions.as_deref(), Some([BrowserAction::DeleteNestedGroup { group, group_path }]) if group == "A" && group_path == &["Folder"]));

        let selected = BTreeSet::from([root_item.clone()]);
        let actions = selected_delete_actions(&selected, &root_item, &context);
        assert!(
            matches!(actions.as_deref(), Some([BrowserAction::DeleteItem { group, group_path, key }]) if group == "A" && group_path.is_empty() && key == "root-card")
        );

        let selected = BTreeSet::from([folder_item.clone()]);
        let actions = selected_delete_actions(&selected, &folder_item, &context);
        assert!(
            matches!(actions.as_deref(), Some([BrowserAction::DeleteItem { group, group_path, key }]) if group == "A" && group_path == &["Folder", "Nested"] && key == "nested-card")
        );
    }

    #[test]
    fn nested_domain_groups_subsume_selected_child_groups_and_cards() {
        let root = PickerId::group("A");
        let child = PickerId::group_path(["A"], "B");
        let card = PickerId::item_in_path(["A", "B"], "b1");
        let hierarchy =
            PickerBrowserHierarchy::new(vec![HNode::group(root.clone(), vec![HNode::group(child.clone(), vec![HNode::item(card.clone())])])]).unwrap();
        let identities = BTreeMap::from([
            (root.clone(), PickerNodeIdentity::Group("A".into())),
            (child.clone(), PickerNodeIdentity::Folder { group: "A".into(), path: vec!["B".into()] }),
            (card.clone(), PickerNodeIdentity::FolderItem { group: "A".into(), path: vec!["B".into()], key: "b1".into() }),
        ]);
        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };

        let selected = BTreeSet::from([root, child.clone(), card]);
        let actions = selected_delete_actions(&selected, &child, &context);
        assert!(matches!(actions.as_deref(), Some([BrowserAction::DeleteGroup(group)]) if group == "A"));
    }

    #[test]
    fn group_context_menu_delete_expands_to_the_mixed_selection() {
        let (hierarchy, identities) = fixture();
        let selected = BTreeSet::from([PickerId::group("A"), PickerId::item("B", "b1")]);
        let mut state = PresetUi::default();
        state.browser_selection.insert("panel".into(), selected);
        let mut events = vec![BrowserAction::DeleteGroup("A".into())];

        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };
        replace_selected_delete_actions(&mut events, 0, &state, "panel", &PickerId::group("A"), &context);

        assert!(
            matches!(events.as_slice(), [BrowserAction::DeleteGroup(group), BrowserAction::DeleteItem { group: item_group, key, .. }] if group == "A" && item_group == "B" && key == "b1")
        );
    }

    #[test]
    fn card_context_menu_delete_expands_to_the_mixed_selection() {
        let (hierarchy, identities) = fixture();
        let clicked = PickerId::item("B", "b1");
        let selected = BTreeSet::from([PickerId::group("A"), clicked.clone()]);
        let mut state = PresetUi::default();
        state.browser_selection.insert("panel".into(), selected);
        let mut events = vec![BrowserAction::DeleteItem { group: "B".into(), group_path: Vec::new(), key: "b1".into() }];

        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };
        replace_selected_delete_actions(&mut events, 0, &state, "panel", &clicked, &context);

        assert!(
            matches!(events.as_slice(), [BrowserAction::DeleteGroup(group), BrowserAction::DeleteItem { group: item_group, key, .. }] if group == "A" && item_group == "B" && key == "b1")
        );
    }

    #[test]
    fn unselected_context_menu_target_keeps_its_original_delete_action() {
        let (hierarchy, identities) = fixture();
        let mut state = PresetUi::default();
        state.browser_selection.insert("panel".into(), BTreeSet::from([PickerId::group("A")]));
        let original = BrowserAction::DeleteGroup("B".into());
        let mut events = vec![original.clone()];

        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };
        replace_selected_delete_actions(&mut events, 0, &state, "panel", &PickerId::group("B"), &context);

        assert!(matches!(events.as_slice(), [BrowserAction::DeleteGroup(group)] if group == "B"));

        let clicked_card = PickerId::item("B", "b1");
        let mut events = vec![BrowserAction::DeleteItem { group: "B".into(), group_path: Vec::new(), key: "b1".into() }];
        replace_selected_delete_actions(&mut events, 0, &state, "panel", &clicked_card, &context);
        assert!(matches!(events.as_slice(), [BrowserAction::DeleteItem { group, key, .. }] if group == "B" && key == "b1"));
    }
}
mod display_layout_tests {
    use super::canvas_drop_target;
    use crate::pickers::browser::items::{item_grid_position, list_layout_geometry};
    use crate::pickers::browser::path_identity_model::PickerId;
    use crate::pickers::state::{PickerDisplayMode, PresetUi};

    #[test]
    fn list_width_is_fixed_only_when_wrap_is_enabled() {
        let (unwrapped, unwrapped_cols, unwrapped_rows) = list_layout_geometry(900.0, 0.0, 20.0, false, Some(198.0), 7);
        assert_eq!(unwrapped.x, 900.0);
        assert_eq!((unwrapped_cols, unwrapped_rows), (1, 7));
        let (unwrapped_large, large_cols, large_rows) = list_layout_geometry(900.0, 0.0, 34.0, false, Some(247.0), 7);
        assert_eq!(unwrapped_large.x, 900.0);
        assert_eq!((large_cols, large_rows), (1, 7));
        let (indented_unwrapped, indented_cols, indented_rows) = list_layout_geometry(900.0, 41.0, 34.0, false, Some(247.0), 7);
        assert_eq!(indented_unwrapped.x, 859.0, "the left hierarchy inset is also subtracted from row width");
        assert_eq!((indented_cols, indented_rows), (1, 7));
        let (narrow, narrow_cols, _) = list_layout_geometry(140.0, 0.0, 20.0, true, Some(198.0), 3);
        assert_eq!(narrow.x, 140.0);
        assert_eq!(narrow_cols, 1);
        let (narrow_large, narrow_large_cols, _) = list_layout_geometry(180.0, 0.0, 34.0, true, Some(247.0), 3);
        assert_eq!(narrow_large.x, 180.0);
        assert_eq!(narrow_large_cols, 1);

        let (wrapped, wrapped_cols, wrapped_rows) = list_layout_geometry(900.0, 0.0, 20.0, true, Some(198.0), 7);
        assert_eq!(wrapped.x, 198.0);
        assert_eq!((wrapped_cols, wrapped_rows), (4, 2));
        let (wrapped_text_only, text_cols, text_rows) = list_layout_geometry(900.0, 0.0, 20.0, true, PickerDisplayMode::TextOnly.list_width(), 7);
        assert_eq!(wrapped_text_only.x, 180.0, "Text Only has its own 180px wrap width");
        assert_eq!((text_cols, text_rows), (5, 2));
        let (wrapped_large, wrapped_large_cols, wrapped_large_rows) = list_layout_geometry(1000.0, 0.0, 34.0, true, Some(247.0), 7);
        assert_eq!(wrapped_large.x, 247.0);
        assert_eq!((wrapped_large_cols, wrapped_large_rows), (4, 2));
    }

    #[test]
    fn wrapped_list_flows_down_each_column_before_moving_right_and_shift_selection_follows_it() {
        let (_, cols, rows) = list_layout_geometry(600.0, 0.0, 20.0, true, Some(198.0), 5);
        assert_eq!((cols, rows), (3, 2));
        assert_eq!(item_grid_position(0, rows, cols, true), (0.0, 0.0));
        assert_eq!(item_grid_position(1, rows, cols, true), (0.0, 1.0));
        assert_eq!(item_grid_position(2, rows, cols, true), (1.0, 0.0));
        assert_eq!(item_grid_position(3, rows, cols, true), (1.0, 1.0));
        assert_eq!(item_grid_position(4, rows, cols, true), (2.0, 0.0));

        let visible = (0..5).map(|index| PickerId::item("group", index.to_string())).collect::<Vec<_>>();
        let mut state = PresetUi::default();
        state.select_browser_node("panel", visible[1].clone(), false);
        state.select_browser_range("panel", &visible, &visible[2]);
        assert_eq!(state.browser_selection["panel"], [visible[1].clone(), visible[2].clone()].into_iter().collect());
    }

    #[test]
    fn canvas_drop_does_not_capture_a_release_inside_the_browser_viewport() {
        let canvas = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 600.0));
        let browser = egui::Rect::from_min_max(egui::pos2(500.0, 100.0), egui::pos2(800.0, 500.0));
        let item = egui::Rect::from_min_max(egui::pos2(520.0, 120.0), egui::pos2(620.0, 160.0));

        assert!(!canvas_drop_target(egui::pos2(700.0, 300.0), item, canvas, browser), "empty browser space is still a browser drop target");
        assert!(!canvas_drop_target(egui::pos2(550.0, 140.0), item, canvas, browser), "the source card is not a canvas drop target");
        assert!(canvas_drop_target(egui::pos2(300.0, 300.0), item, canvas, browser), "a release over the actual canvas remains an application drop");
    }
}
mod filter_projection_tests {
    use super::{GroupView, HierarchyOrderEntry, ItemView, filter_groups, group_render_segments, item_occurrence_position, test_projection_keys};

    fn group(name: &str, items: Vec<ItemView>) -> GroupView {
        GroupView { label: String::new(), name: name.into(), root_only: false, items }
    }

    fn item(key: &str, name: &str, group_path: &[&str]) -> ItemView {
        ItemView { key: key.into(), name: name.into(), group_path: group_path.iter().map(|part| (*part).into()).collect() }
    }

    #[test]
    fn filtering_keeps_identity_order_and_matches_root_or_nested_group_names() {
        let groups = vec![
            group("Warm", vec![item("sunset-id", "Sunset", &["Favorites", "Sky"]), item("ember-id", "Ember", &[])]),
            group("Cool", vec![item("ocean-id", "Ocean", &[])]),
        ];

        let by_nested_group = filter_groups(&groups, "sky");
        assert_eq!(by_nested_group.len(), 1);
        assert_eq!(by_nested_group[0].items.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), ["sunset-id"]);

        let by_item = filter_groups(&groups, "ember");
        assert_eq!(by_item.len(), 1);
        assert_eq!(by_item[0].items.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), ["ember-id"]);

        let by_group = filter_groups(&groups, "WARM");
        assert_eq!(by_group[0].items.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), ["sunset-id", "ember-id"]);

        let all = filter_groups(&groups, "  ");
        assert_eq!(all.iter().map(|group| group.name.as_str()).collect::<Vec<_>>(), ["Warm", "Cool"]);
    }

    #[test]
    fn occurrence_lookup_distinguishes_items_with_the_same_display_name() {
        let groups = vec![group("Brushes", vec![item("brush-occurrence-a", "Soft Round", &[]), item("brush-occurrence-b", "Soft Round", &[])])];

        assert_eq!(item_occurrence_position(&groups, "brush-occurrence-a"), Some((0, 0)));
        assert_eq!(item_occurrence_position(&groups, "brush-occurrence-b"), Some((0, 1)));
    }

    #[test]
    fn adjacent_root_cards_share_an_unindented_grid_segment() {
        let groups = vec![GroupView {
            label: String::new(),
            name: "Presets".into(),
            root_only: true,
            items: vec![item("first", "First", &[]), item("second", "Second", &[])],
        }];
        let orders = std::collections::BTreeMap::from([(
            "".into(),
            vec![
                HierarchyOrderEntry::RootItem { group: "Presets".into(), key: "first".into() },
                HierarchyOrderEntry::RootItem { group: "Presets".into(), key: "second".into() },
            ],
        )]);

        let segments = group_render_segments(&groups, &[], &Default::default(), &orders);

        assert_eq!(segments.len(), 1);
        assert!(segments[0].root_items);
        assert_eq!(segments[0].depth, 0);
        assert_eq!(segments[0].item_indices, [(0, 0), (0, 1)]);
    }

    #[test]
    fn root_card_runs_split_at_groups_and_retain_each_source_group() {
        let groups = vec![
            group("First", vec![item("first-a", "First A", &[]), item("first-b", "First B", &[])]),
            group("Middle", vec![item("middle", "Middle", &[])]),
            group("Last", vec![item("last", "Last", &[])]),
        ];
        let orders = std::collections::BTreeMap::from([(
            "".into(),
            vec![
                HierarchyOrderEntry::Group("First".into()),
                HierarchyOrderEntry::RootItem { group: "First".into(), key: "first-a".into() },
                HierarchyOrderEntry::Group("Middle".into()),
                HierarchyOrderEntry::RootItem { group: "Last".into(), key: "last".into() },
                HierarchyOrderEntry::Group("Last".into()),
                HierarchyOrderEntry::RootItem { group: "First".into(), key: "first-b".into() },
            ],
        )]);

        let segments = group_render_segments(&groups, &[(0, 0), (1, 0), (2, 0)], &Default::default(), &orders);

        assert_eq!(
            segment_summary(&segments, &groups),
            [
                ("First".into(), true, vec![]),
                ("First".into(), false, vec!["first-a".into()]),
                ("Middle".into(), true, vec!["middle".into()]),
                ("Last".into(), false, vec!["last".into()]),
                ("Last".into(), true, vec![]),
                ("First".into(), false, vec!["first-b".into()]),
            ]
        );
    }

    #[test]
    fn consecutive_root_cards_from_different_backing_groups_share_one_segment() {
        let groups = vec![
            group("First", vec![item("first-a", "First A", &[]), item("first-after", "First after", &[])]),
            group("Second", vec![item("second-a", "Second A", &[])]),
            group("Middle", vec![]),
        ];
        let orders = std::collections::BTreeMap::from([(
            "".into(),
            vec![
                HierarchyOrderEntry::RootItem { group: "First".into(), key: "first-a".into() },
                HierarchyOrderEntry::RootItem { group: "Second".into(), key: "second-a".into() },
                HierarchyOrderEntry::Group("Middle".into()),
                HierarchyOrderEntry::RootItem { group: "First".into(), key: "first-after".into() },
            ],
        )]);

        let segments = group_render_segments(&groups, &[(0, 0), (1, 0), (2, 0)], &Default::default(), &orders);

        assert_eq!(segments.len(), 5, "each root card bunch must remain a single segment, with the intervening backing groups preserved");
        assert!(segments[0].root_items);
        assert_eq!(segments[0].item_indices, [(0, 0), (1, 0)]);
        assert!(segments[1].show_header);
        assert_eq!(segments[1].group_index, 2);
        assert!(segments[2].root_items);
        assert_eq!(segments[2].item_indices, [(0, 1)]);
        assert!(segments[3].show_header);
        assert_eq!(segments[3].group_index, 0);
        assert!(segments[4].show_header);
        assert_eq!(segments[4].group_index, 1);
    }

    fn segment_summary(segments: &[crate::pickers::browser::projection::GroupRenderSegment], groups: &[GroupView]) -> Vec<(String, bool, Vec<String>)> {
        segments
            .iter()
            .map(|segment| {
                let group = &groups[segment.group_index];
                let items = segment
                    .item_indices
                    .iter()
                    .filter_map(|(group_index, item_index)| groups.get(*group_index)?.items.get(*item_index))
                    .map(|item| item.key.clone())
                    .collect();
                (group.name.clone(), segment.show_header, items)
            })
            .collect()
    }

    #[test]
    fn unified_sibling_order_splits_card_runs_at_group_positions() {
        let groups = vec![
            group("Parent", vec![item("a", "A", &[]), item("b", "B", &[]), item("c", "C", &[])]),
            group("Before A", vec![item("x", "X", &[])]),
            group("Before C", vec![item("y", "Y", &[])]),
        ];
        // The persisted sequence is the sole source of sibling positioning, regardless of the
        // groups' library/display order.
        let display = [(0, 0), (2, 1), (1, 1)];
        let parents = [("Before A".into(), "Parent".into()), ("Before C".into(), "Parent".into())].into();
        let orders = [(
            "Parent".into(),
            vec![
                HierarchyOrderEntry::Group("Before A".into()),
                HierarchyOrderEntry::Item("a".into()),
                HierarchyOrderEntry::Item("b".into()),
                HierarchyOrderEntry::Group("Before C".into()),
                HierarchyOrderEntry::Item("c".into()),
            ],
        )]
        .into();

        let segments = group_render_segments(&groups, &display, &parents, &orders);

        assert_eq!(
            segment_summary(&segments, &groups),
            [
                ("Parent".into(), true, vec![]),
                ("Before A".into(), true, vec!["x".into()]),
                ("Parent".into(), false, vec!["a".into(), "b".into()]),
                ("Before C".into(), true, vec!["y".into()]),
                ("Parent".into(), false, vec!["c".into()]),
            ]
        );
        assert_eq!(segments.iter().filter(|segment| segment.show_header).count(), groups.len());
    }

    #[test]
    fn sibling_sequence_keeps_empty_groups_and_appends_unlisted_entries() {
        let groups =
            vec![group("Parent", vec![item("a", "A", &[])]), group("First", vec![]), group("Second", vec![]), group("Stale", vec![]), group("Append", vec![])];
        let display = [(0, 0), (1, 1), (2, 1), (3, 1), (4, 1)];
        let parents =
            [("First".into(), "Parent".into()), ("Second".into(), "Parent".into()), ("Stale".into(), "Parent".into()), ("Append".into(), "Parent".into())]
                .into();
        let orders = [(
            "Parent".into(),
            vec![HierarchyOrderEntry::Group("Second".into()), HierarchyOrderEntry::Item("a".into()), HierarchyOrderEntry::Group("First".into())],
        )]
        .into();

        let segments = group_render_segments(&groups, &display, &parents, &orders);

        assert_eq!(
            segment_summary(&segments, &groups),
            [
                ("Parent".into(), true, vec![]),
                ("Second".into(), true, vec![]),
                ("Parent".into(), false, vec!["a".into()]),
                ("First".into(), true, vec![]),
                ("Stale".into(), true, vec![]),
                ("Append".into(), true, vec![]),
            ]
        );
    }

    #[test]
    fn typed_root_items_distinguish_duplicate_keys_from_different_groups() {
        use super::build_hierarchy_projection;
        use crate::pickers::browser::identity::PickerNodeIdentity;
        use crate::pickers::browser::path_identity_model::{HierarchyNode, PickerIdRegistry};

        let groups = vec![group("First", vec![item("same", "Same", &[])]), group("Second", vec![item("same", "Same", &[])])];
        let display = [(0, 0), (1, 0)];
        let orders = [
            (
                "".into(),
                vec![
                    HierarchyOrderEntry::RootItem { group: "First".into(), key: "same".into() },
                    HierarchyOrderEntry::RootItem { group: "Second".into(), key: "same".into() },
                ],
            ),
            ("First".into(), vec![HierarchyOrderEntry::Item("same".into())]),
            ("Second".into(), vec![HierarchyOrderEntry::Item("same".into())]),
        ]
        .into();
        let (_, hierarchy, identities) =
            build_hierarchy_projection(&groups, &display, &Default::default(), &orders, &test_projection_keys(&groups), &mut PickerIdRegistry::default())
                .unwrap();
        let root_items: Vec<_> = hierarchy.roots().iter().filter(|node| matches!(node, HierarchyNode::Item(_))).collect();
        assert_eq!(root_items.len(), 2);
        assert_eq!(identities[root_items[0].id()], PickerNodeIdentity::Item { group: "First".into(), key: "same".into() });
        assert_eq!(identities[root_items[1].id()], PickerNodeIdentity::Item { group: "Second".into(), key: "same".into() });
        assert!(hierarchy.roots().iter().all(|node| !node.is_group() || node.children().is_empty()));
    }

    #[test]
    fn projection_keeps_group_folder_and_card_ids_stable_when_sibling_order_changes() {
        use super::build_hierarchy_projection;
        use crate::pickers::browser::identity::PickerNodeIdentity;
        use crate::pickers::browser::path_identity_model::{PickerId, PickerIdRegistry};

        let groups = vec![
            group("A", vec![item("a-root", "A root", &[]), item("a-nested", "A nested", &["Folder", "Inner"])]),
            group("B", vec![item("b-card", "B card", &[])]),
        ];
        let first_orders = std::collections::BTreeMap::from([
            ("".into(), vec![HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Group("B".into())]),
            ("A".into(), vec![HierarchyOrderEntry::Item("a-root".into()), HierarchyOrderEntry::Item("a-nested".into())]),
            ("B".into(), vec![HierarchyOrderEntry::Item("b-card".into())]),
        ]);
        let second_orders = std::collections::BTreeMap::from([
            ("".into(), vec![HierarchyOrderEntry::Group("B".into()), HierarchyOrderEntry::Group("A".into())]),
            ("A".into(), vec![HierarchyOrderEntry::Item("a-nested".into()), HierarchyOrderEntry::Item("a-root".into())]),
            ("B".into(), vec![HierarchyOrderEntry::Item("b-card".into())]),
        ]);
        let mut registry = PickerIdRegistry::with_scope(77);
        let (_, first_tree, first) =
            build_hierarchy_projection(&groups, &[(0, 0), (1, 0)], &Default::default(), &first_orders, &test_projection_keys(&groups), &mut registry).unwrap();
        let (_, second_tree, second) =
            build_hierarchy_projection(&groups, &[(1, 0), (0, 0)], &Default::default(), &second_orders, &test_projection_keys(&groups), &mut registry).unwrap();

        let by_identity = |identities: std::collections::BTreeMap<PickerId, PickerNodeIdentity>| {
            identities.into_iter().map(|(id, identity)| (identity, id)).collect::<std::collections::BTreeMap<_, _>>()
        };
        let first_ids = by_identity(first);
        let second_ids = by_identity(second);

        assert_eq!(first_ids, second_ids, "reordering groups, cards and nested folders must not allocate new runtime IDs");
        assert_ne!(first_tree, second_tree, "the projected order should actually change in this fixture");
        assert!(first_ids.contains_key(&PickerNodeIdentity::Folder { group: "A".into(), path: vec!["Folder".into()] }));
        assert!(first_ids.contains_key(&PickerNodeIdentity::Folder { group: "A".into(), path: vec!["Folder".into(), "Inner".into()] }));
        assert!(first_ids.contains_key(&PickerNodeIdentity::FolderItem {
            group: "A".into(),
            path: vec!["Folder".into(), "Inner".into()],
            key: "a-nested".into()
        }));
    }

    #[test]
    fn unified_order_supports_empty_parent_and_nested_group_sequences() {
        let groups = vec![group("Parent", vec![]), group("Child", vec![item("b", "B", &[])]), group("Grandchild", vec![])];
        let display = [(0, 0), (1, 1), (2, 2)];
        let parents = [("Child".into(), "Parent".into()), ("Grandchild".into(), "Child".into())].into();
        let orders = [
            ("Parent".into(), vec![HierarchyOrderEntry::Group("Child".into())]),
            ("Child".into(), vec![HierarchyOrderEntry::Group("Grandchild".into()), HierarchyOrderEntry::Item("b".into())]),
        ]
        .into();

        let segments = group_render_segments(&groups, &display, &parents, &orders);

        assert_eq!(
            segment_summary(&segments, &groups),
            [("Parent".into(), true, vec![]), ("Child".into(), true, vec![]), ("Grandchild".into(), true, vec![]), ("Child".into(), false, vec!["b".into()]),]
        );
        assert_eq!(segments.iter().filter(|segment| segment.show_header).count(), groups.len());
    }

    #[test]
    fn malformed_group_parent_cycles_are_emitted_once_without_recursing_forever() {
        let groups = vec![group("A", vec![]), group("B", vec![])];
        let display = [(0, 0), (1, 0)];
        let parents = [("A".into(), "B".into()), ("B".into(), "A".into())].into();

        let segments = group_render_segments(&groups, &display, &parents, &Default::default());

        assert_eq!(segment_summary(&segments, &groups).iter().map(|(name, _, _)| name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    }
}
