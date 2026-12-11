//! Shared execution of browser actions and translation into domain commands.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::pickers::browser::action_plan::{PreparedAction, PreparedAfterCommand, PreparedCommand};
use crate::pickers::browser::action_transitions;
use crate::pickers::browser::asset_browser::BrowserAction;
use crate::pickers::browser::group_creation;
pub(crate) use crate::pickers::browser::hierarchy_actions::{FolderNodePath, expand_creation_destination, folder_creation_plan};
pub(crate) fn run(app: &mut PhotocraftApp, id: &str, p: Value) -> Option<Value> {
    match app.run(id, p) {
        Ok(v) => Some(v),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            None
        }
    }
}

/// Shared handling of the generic events through `<prefix>.edit` / `.new`.
pub(crate) fn generic(
    app: &mut PhotocraftApp,
    panel: &str,
    prefix: &str,
    action_adapter: crate::pickers::adapters::GenericBrowserAdapter,
    e: &BrowserAction,
    new_params: Value,
) -> bool {
    let mut state = std::mem::take(&mut app.ui.presets_ui);
    let handled = generic_with_state(app, &mut state, panel, prefix, action_adapter, e, new_params);
    app.ui.presets_ui = state;
    handled
}

/// Shared handling for callers that temporarily own picker state while composing a panel menu.
pub(crate) fn generic_with_state(
    app: &mut PhotocraftApp,
    state: &mut crate::pickers::state::PresetUi,
    panel: &str,
    prefix: &str,
    action_adapter: crate::pickers::adapters::GenericBrowserAdapter,
    e: &BrowserAction,
    new_params: Value,
) -> bool {
    let edit = format!("{prefix}.edit");
    if let Some(prepared) = prepare_domain_action(state, panel, action_adapter, e, &edit) {
        return execute_prepared_action(app, state, panel, prepared);
    }
    if let BrowserAction::CreateGroup(name) = e {
        let selection = state
            .browser_selection_snapshot
            .get(panel)
            .filter(|selection| !selection.targets.is_empty())
            .cloned()
            .unwrap_or_else(|| action_transitions::generic_active_selection(app, state, panel, action_adapter));
        if !selection.targets.is_empty() {
            state.browser_selection_snapshot.insert(panel.to_owned(), selection.clone());
        }
        let (command, params) = action_adapter.group_command(&edit, crate::pickers::adapters::GenericGroupAction::Create, None, Some(name));
        return execute_prepared_action(
            app,
            state,
            panel,
            PreparedAction {
                commands: vec![PreparedCommand {
                    id: Some(command),
                    params,
                    transition: None,
                    after: Some(PreparedAfterCommand::CreatedGroup { adapter: action_adapter, prefix: prefix.to_owned(), selection }),
                    failure_remaining_targets: None,
                }],
                clear_deleted_group_selection: None,
            },
        );
    }
    match e {
        BrowserAction::BeginInlineRenameItem(group, item) => {
            state.item_rename_queue.clear();
            state.item_renaming = Some(crate::pickers::state::ItemRenameState {
                panel: panel.to_owned(),
                group: group.clone(),
                group_path: item.group_path.clone(),
                key: item.key.clone(),
                text: item.name.clone(),
                focused: false,
            });
            true
        }
        BrowserAction::CancelInlineRenameItem => {
            state.item_renaming = None;
            state.item_rename_queue.clear();
            true
        }
        BrowserAction::BeginInlineRenameGroup { group, group_path } => {
            state.item_renaming = None;
            state.item_rename_queue.clear();
            state.inline_group_renaming = Some(crate::pickers::state::InlineGroupRenameState {
                panel: panel.to_owned(),
                group: group.clone(),
                group_path: group_path.clone(),
                text: group_path.last().cloned().unwrap_or_else(|| group.clone()),
                focused: false,
            });
            true
        }
        BrowserAction::CancelInlineRenameGroup => {
            state.inline_group_renaming = None;
            true
        }
        // The shared popup layer consumes this combined request and presents card renames
        // before group renames; it should not reach domain dispatch.
        BrowserAction::BeginRenameSelection { .. } => true,
        BrowserAction::NewGroup => false,
        // Creation is normally handled by the prepared-action path above. Keep this arm
        // defensive: an unexpected future routing change must not turn a UI action into a panic.
        BrowserAction::CreateGroup(_) => false,
        BrowserAction::NewNamed(name) => {
            let mut params = new_params;
            params["name"] = json!(name);
            generic_with_state(app, state, panel, prefix, action_adapter, &BrowserAction::New, params)
        }
        BrowserAction::New => {
            // Selection order is authoritative: the final selected node determines the insertion
            // destination, whether it is a card, group, or folder.
            let destination = state
                .browser_selection_snapshot
                .get(panel)
                .filter(|selection| !selection.targets.is_empty())
                .and_then(|selection| selection.targets.last().cloned())
                .or_else(|| action_transitions::generic_active_selection(app, state, panel, action_adapter).targets.into_iter().last());
            let destination_item = match &destination {
                Some(crate::pickers::browser::selection::SelectionTarget::Item { group, key, path }) => Some((group.clone(), key.clone(), path.clone())),
                _ => None,
            };
            let root_destination = destination.is_none();
            let selected_root_item = destination_item.as_ref().is_some_and(|(group, key, path)| {
                path.is_empty()
                    && state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get("")).is_some_and(|entries| {
                        entries.contains(&crate::pickers::state::HierarchyOrderEntry::RootItem { group: group.clone(), key: key.clone() })
                    })
            });
            let root_owner = root_destination.then(|| action_adapter.root_item_group(app)).flatten();
            let (destination_group, destination_folder, insertion_index) = if let Some(owner) = root_owner.clone() {
                let len = action_adapter.group_len(app, &owner);
                (Some(owner), Vec::new(), Some(len))
            } else {
                match destination {
                    Some(crate::pickers::browser::selection::SelectionTarget::Group(group)) => {
                        let len = action_adapter.group_len(app, &group);
                        (Some(group), Vec::new(), Some(len))
                    }
                    Some(crate::pickers::browser::selection::SelectionTarget::Folder { group, path }) => {
                        let len = action_adapter.group_len(app, &group);
                        (Some(group), path, Some(len))
                    }
                    Some(crate::pickers::browser::selection::SelectionTarget::Item { group, key, path }) => {
                        let index = action_adapter.item_index(app, &group, &key).map(|index| index + 1);
                        (Some(group), path, index)
                    }
                    None => (None, Vec::new(), None),
                }
            };
            let empty_library = action_adapter.empty_library(app);
            let new_group = action_adapter.creation_group(destination_group.clone(), state.selected_group.get(panel).cloned());
            let (command, params) = action_adapter.new_item_command(prefix, new_params, empty_library, new_group.as_deref(), insertion_index);
            execute_prepared_action(
                app,
                state,
                panel,
                PreparedAction {
                    commands: vec![PreparedCommand {
                        id: Some(command),
                        params,
                        transition: None,
                        after: Some(PreparedAfterCommand::CreatedItem {
                            adapter: action_adapter,
                            prefix: prefix.to_owned(),
                            destination_group,
                            destination_folder,
                            insertion_index,
                            insertion_anchor: destination_item,
                            root_destination,
                            selected_root_item,
                        }),
                        failure_remaining_targets: None,
                    }],
                    clear_deleted_group_selection: None,
                },
            )
        }
        BrowserAction::AppendDefault => action_adapter.append_default_command().is_some_and(|(command, params)| run(app, &command, params).is_some()),
        BrowserAction::SelectItem { .. }
        | BrowserAction::Drop(_, _)
        | BrowserAction::Import
        | BrowserAction::ExportSelected(_)
        | BrowserAction::ExportAll(_)
        | BrowserAction::CopyItem { .. } => false,
        _ => false,
    }
}

fn prepare_domain_action(
    state: &crate::pickers::state::PresetUi,
    panel: &str,
    adapter: crate::pickers::adapters::GenericBrowserAdapter,
    action: &BrowserAction,
    edit: &str,
) -> Option<PreparedAction> {
    use crate::pickers::adapters::GenericGroupAction;

    let mut commands = Vec::new();
    let mut clear_deleted_group_selection = None;
    match action {
        BrowserAction::RenameItem { group, group_path, key, text } => {
            let (id, params) = adapter.rename_item_command(edit, group, key, text);
            commands.push(PreparedCommand {
                id: Some(id),
                params,
                transition: Some(action_transitions::PickerTransition::RenameItem {
                    adapter,
                    group: group.clone(),
                    group_path: group_path.clone(),
                    key: key.clone(),
                    new_name: text.clone(),
                }),
                after: None,
                failure_remaining_targets: None,
            });
        }
        BrowserAction::DeleteItem { group, group_path, key } => {
            let (id, params) = adapter.delete_item_command(edit, group, key);
            commands.push(PreparedCommand {
                id: Some(id),
                params,
                transition: Some(action_transitions::PickerTransition::DeleteItem {
                    adapter,
                    group: group.clone(),
                    group_path: group_path.clone(),
                    key: key.clone(),
                }),
                after: None,
                failure_remaining_targets: None,
            });
        }
        BrowserAction::Move(key, destination) => {
            let (id, params) = adapter.move_item_command(edit, key, None, destination, None);
            commands.push(PreparedCommand { id: Some(id), params, transition: None, after: None, failure_remaining_targets: None });
        }
        BrowserAction::RenameGroup(group, name) => {
            let (id, params) = adapter.group_command(edit, GenericGroupAction::Rename, Some(group), Some(name));
            commands.push(PreparedCommand {
                id: Some(id),
                params,
                transition: Some(action_transitions::PickerTransition::RenameGroup { old_name: group.clone(), new_name: name.clone() }),
                after: None,
                failure_remaining_targets: None,
            });
        }
        BrowserAction::RenameNestedGroup { group_path, text, .. } => {
            let group = group_path.last()?.clone();
            let (id, params) = adapter.group_command(edit, GenericGroupAction::Rename, Some(&group), Some(text));
            commands.push(PreparedCommand {
                id: Some(id),
                params,
                transition: Some(action_transitions::PickerTransition::RenameGroup { old_name: group, new_name: text.clone() }),
                after: None,
                failure_remaining_targets: None,
            });
        }
        BrowserAction::DeleteGroup(group) => {
            let deletion_order = state.layout.group_deletion_order(panel, group);
            for name in &deletion_order {
                let (id, params) = adapter.group_command(edit, GenericGroupAction::Delete, Some(name), None);
                commands.push(PreparedCommand {
                    id: Some(id),
                    params,
                    transition: Some(action_transitions::PickerTransition::DeleteGroup { group: name.clone() }),
                    after: None,
                    failure_remaining_targets: None,
                });
            }
            clear_deleted_group_selection = Some(deletion_order);
        }
        BrowserAction::DeleteNestedGroup { group_path, .. } => {
            let group = group_path.last()?;
            let deletion_order = state.layout.group_deletion_order(panel, group);
            for name in &deletion_order {
                let (id, params) = adapter.group_command(edit, GenericGroupAction::Delete, Some(name), None);
                commands.push(PreparedCommand {
                    id: Some(id),
                    params,
                    transition: Some(action_transitions::PickerTransition::DeleteGroup { group: name.clone() }),
                    after: None,
                    failure_remaining_targets: None,
                });
            }
            clear_deleted_group_selection = Some(deletion_order);
        }
        _ => return None,
    }
    Some(PreparedAction { commands, clear_deleted_group_selection })
}

/// Execute prepared commands in order, applying each generic state transition only
/// after its corresponding command succeeds. Earlier successful steps remain applied
/// if a later command in a multi-command action fails.
fn execute_prepared_action(app: &mut PhotocraftApp, state: &mut crate::pickers::state::PresetUi, panel: &str, prepared: PreparedAction) -> bool {
    let mut successfully_deleted_groups = Vec::new();
    for command in prepared.commands {
        let result = if let Some(id) = command.id.as_deref() { run(app, id, command.params) } else { Some(Value::Null) };
        let Some(result) = result else {
            if let Some(remaining) = command.failure_remaining_targets {
                app.ui.status_error = true;
                state.pending_error_dialogs.insert(panel.to_owned(), format!("There was an error while creating the group. {}", app.ui.status));
                action_transitions::retain_browser_selection_targets(state, panel, &remaining);
                return true;
            }
            if let Some(PreparedAfterCommand::CreatedGroup { selection, .. }) = command.after.as_ref() {
                state.pending_error_dialogs.insert(panel.to_owned(), format!("There was an error while creating the group. {}", app.ui.status));
                if !selection.targets.is_empty() {
                    state.browser_selection_snapshot.insert(panel.to_owned(), selection.clone());
                }
            }
            action_transitions::clear_deleted_group_selection(state, panel, &successfully_deleted_groups);
            return false;
        };
        if let Some(transition) = command.transition {
            if let action_transitions::PickerTransition::DeleteGroup { group } = &transition {
                successfully_deleted_groups.push(group.clone());
            }
            action_transitions::apply_picker_transition(state, panel, transition);
        }
        if let Some(after) = command.after {
            match after {
                PreparedAfterCommand::CreatedItem {
                    adapter,
                    prefix,
                    destination_group,
                    destination_folder,
                    insertion_index,
                    mut insertion_anchor,
                    root_destination,
                    selected_root_item,
                } => {
                    let Some(name) = result
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|name| !name.trim().is_empty())
                        .or_else(|| result.get("pattern").and_then(Value::as_str).filter(|name| !name.trim().is_empty()))
                        .map(str::to_owned)
                    else {
                        app.ui.status_error = true;
                        state.pending_error_dialogs.insert(panel.to_owned(), "The item was created, but the command returned no item identity.".to_owned());
                        action_transitions::clear_deleted_group_selection(state, panel, &successfully_deleted_groups);
                        return true;
                    };
                    let group = result
                        .get("group")
                        .and_then(Value::as_str)
                        .filter(|group| !group.trim().is_empty())
                        .map(str::to_owned)
                        .or_else(|| destination_group.filter(|group| !group.trim().is_empty()))
                        .or_else(|| adapter.item_group(app, &name).filter(|group| !group.trim().is_empty()));
                    if adapter.moves_created_item()
                        && let (Some(group), Some(index)) = (group.as_deref(), insertion_index)
                        && let Some((id, params)) = adapter.move_created_item_command(&format!("{prefix}.edit"), &name, group, index)
                        && run(app, &id, params).is_none()
                    {
                        insertion_anchor = None;
                    }
                    action_transitions::apply_created_item_transition(
                        app,
                        state,
                        panel,
                        adapter,
                        &name,
                        group.as_deref(),
                        &destination_folder,
                        insertion_anchor.as_ref(),
                        root_destination,
                        selected_root_item,
                    );
                }
                PreparedAfterCommand::CreatedGroup { adapter, prefix, selection } => {
                    let Some(group) = result.get("group").and_then(Value::as_str).filter(|group| !group.trim().is_empty()).map(str::to_owned) else {
                        app.ui.status_error = true;
                        state.pending_error_dialogs.insert(panel.to_owned(), "The group was created, but the command returned no group identity.".to_owned());
                        if !selection.targets.is_empty() {
                            state.browser_selection_snapshot.insert(panel.to_owned(), selection);
                        }
                        action_transitions::clear_deleted_group_selection(state, panel, &successfully_deleted_groups);
                        return true;
                    };
                    app.ui.status_error = false;
                    let moves = group_creation::prepare_group_creation_moves(app, state, panel, &prefix, adapter, &group, &selection);
                    if !execute_prepared_action(app, state, panel, moves) {
                        let error = app.ui.status.clone();
                        app.ui.status_error = true;
                        state.pending_error_dialogs.insert(panel.to_owned(), format!("There was an error while creating the group. {error}"));
                        return true;
                    }
                    if app.ui.status_error {
                        continue;
                    }
                    state.clear_browser_selection(panel);
                    state.clear_selected(panel);
                    state.selected_group.insert(panel.to_owned(), group.clone());
                    state.selected_group_path.insert(panel.to_owned(), Vec::new());
                    expand_creation_destination(state, panel, adapter, &group, &[]);
                    state.inline_group_renaming = Some(crate::pickers::state::InlineGroupRenameState {
                        panel: panel.to_owned(),
                        group: group.clone(),
                        group_path: Vec::new(),
                        text: group,
                        focused: false,
                    });
                }
            }
        }
    }
    if prepared.clear_deleted_group_selection.is_some() {
        action_transitions::clear_deleted_group_selection(state, panel, &successfully_deleted_groups);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{expand_creation_destination, generic};
    use crate::PhotocraftApp;
    use crate::pickers::browser::hierarchy_actions::folder_node_path;
    use crate::pickers::browser::{
        asset_browser::BrowserAction,
        selection::{BrowserSelection, SelectionTarget},
    };
    use serde_json::json;

    #[test]
    fn generic_creation_expands_nested_destinations_for_every_standard_asset_picker() {
        for panel in ["patterns", "styles", "shapes", "swatches"] {
            let mut state = crate::pickers::state::PresetUi::default();
            state.layout.set_hierarchy_order(
                panel,
                "",
                vec![
                    crate::pickers::state::HierarchyOrderEntry::Group("Parent".into()),
                    crate::pickers::state::HierarchyOrderEntry::Group("Sibling".into()),
                    crate::pickers::state::HierarchyOrderEntry::Group("Other".into()),
                ],
            );
            state.layout.set_hierarchy_order(panel, "Parent", vec![crate::pickers::state::HierarchyOrderEntry::Group("Destination".into())]);
            state.layout.expanded_groups.insert(format!("{panel}/Sibling"));
            state.layout.toggled.insert(format!("{panel}/Destination/Folder"));

            expand_creation_destination(&mut state, panel, crate::pickers::adapters::GenericBrowserAdapter::Gradients, "Destination", &["Folder".into()]);

            assert!(crate::pickers::browser::groups::group_open(&state, panel, "Parent"), "the destination's ancestor must open for {panel}");
            assert!(crate::pickers::browser::groups::group_open(&state, panel, "Destination"), "the destination group must open for {panel}");
            assert!(crate::pickers::browser::groups::group_open(&state, panel, "Sibling"), "an unrelated group that was open must remain open for {panel}");
            assert!(!crate::pickers::browser::groups::group_open(&state, panel, "Other"), "an unrelated collapsed group must remain closed for {panel}");
            assert!(!state.layout.toggled.contains(&format!("{panel}/Destination/Folder")), "the destination folder must open for {panel}");
        }
    }

    #[test]
    fn only_explicitly_lifted_cards_are_treated_as_root_items_during_folder_planning() {
        use crate::pickers::state::HierarchyOrderEntry as Entry;

        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order("swatches", "", vec![Entry::Group("A".into()), Entry::Group("B".into())]);
        let regular = SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "regular".into() };
        let regular_path = folder_node_path(&state, "swatches", &regular, Some("A")).unwrap();
        assert_eq!(regular_path.parent, vec!["A".to_owned()]);
        assert_eq!(regular_path.entry, Entry::Item("regular".into()));

        state.layout.set_hierarchy_order(
            "swatches",
            "",
            vec![Entry::Group("A".into()), Entry::RootItem { group: "A".into(), key: "root".into() }, Entry::Group("B".into())],
        );
        let root = SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "root".into() };
        let root_path = folder_node_path(&state, "swatches", &root, Some("A")).unwrap();
        assert!(root_path.parent.is_empty());
        assert_eq!(root_path.entry, Entry::RootItem { group: "A".into(), key: "root".into() });

        let ungrouped = SelectionTarget::Item { group: String::new(), path: Vec::new(), key: "ungrouped".into() };
        let ungrouped_path = folder_node_path(&state, "swatches", &ungrouped, None).unwrap();
        assert!(ungrouped_path.parent.is_empty());
        assert_eq!(ungrouped_path.entry, Entry::RootItem { group: String::new(), key: "ungrouped".into() });
    }

    #[test]
    fn generic_creation_after_a_group_card_updates_the_mixed_sibling_order() {
        use crate::pickers::state::HierarchyOrderEntry as Entry;

        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let group = app.session.presets.swatches[0].name.clone();
        app.run("swatches.add", json!({"name":"Anchor", "group":group.clone()})).unwrap();
        app.run("swatches.add", json!({"name":"Other", "group":group.clone()})).unwrap();
        app.ui.presets_ui.browser_selection_snapshot.insert(
            "swatches".into(),
            BrowserSelection { targets: vec![SelectionTarget::Item { group: group.clone(), path: Vec::new(), key: "Anchor".into() }], ..Default::default() },
        );

        assert!(generic(&mut app, "swatches", "swatches", crate::pickers::adapters::GenericBrowserAdapter::Swatches, &BrowserAction::New, json!({})));

        let created = app.ui.presets_ui.selected["swatches"].clone();
        let siblings = &app.ui.presets_ui.layout.hierarchy_order["swatches"][&group];
        let anchor_index = siblings.iter().position(|entry| entry == &Entry::Item("Anchor".into())).unwrap();
        assert_eq!(siblings.get(anchor_index + 1), Some(&Entry::Item(created)));
        assert_eq!(siblings.get(anchor_index + 2), Some(&Entry::Item("Other".into())));
    }

    #[test]
    fn generic_creation_without_selection_appends_a_root_item_after_root_groups() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let first_group = app.session.presets.swatches.first().map(|group| group.name.clone()).unwrap_or_default();
        let root_groups =
            app.session.presets.swatches.iter().map(|group| crate::pickers::state::HierarchyOrderEntry::Group(group.name.clone())).collect::<Vec<_>>();
        assert!(generic(&mut app, "swatches", "swatches", crate::pickers::adapters::GenericBrowserAdapter::Swatches, &BrowserAction::New, json!({})));

        let created = app.ui.presets_ui.selected.get("swatches").cloned().expect("the new swatch becomes selected");
        let group = app.ui.presets_ui.selected_group.get("swatches").cloned().expect("the new swatch retains its backing group");
        assert_eq!(group, if first_group.is_empty() { "Swatches".into() } else { first_group });
        assert!(!app.ui.presets_ui.layout.expanded_groups.contains(&format!("swatches/{}", crate::pickers::state::escape_hierarchy_key_part(&group))));
        let root = &app.ui.presets_ui.layout.hierarchy_order["swatches"][""];
        assert_eq!(&root[..root_groups.len()], root_groups.as_slice());
        assert_eq!(root.last(), Some(&crate::pickers::state::HierarchyOrderEntry::RootItem { group, key: created }));
    }

    #[test]
    fn generic_creation_after_a_root_card_stays_at_root_and_inserts_immediately_after_it() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        assert!(generic(&mut app, "swatches", "swatches", crate::pickers::adapters::GenericBrowserAdapter::Swatches, &BrowserAction::New, json!({})));
        let first = app.ui.presets_ui.selected["swatches"].clone();
        assert!(generic(&mut app, "swatches", "swatches", crate::pickers::adapters::GenericBrowserAdapter::Swatches, &BrowserAction::New, json!({})));
        let second = app.ui.presets_ui.selected["swatches"].clone();
        let owner = app.ui.presets_ui.selected_group["swatches"].clone();
        app.ui.presets_ui.browser_selection_snapshot.insert(
            "swatches".into(),
            BrowserSelection { targets: vec![SelectionTarget::Item { group: owner.clone(), path: Vec::new(), key: first.clone() }], ..Default::default() },
        );

        assert!(generic(&mut app, "swatches", "swatches", crate::pickers::adapters::GenericBrowserAdapter::Swatches, &BrowserAction::New, json!({})));

        let created = app.ui.presets_ui.selected["swatches"].clone();
        let root = &app.ui.presets_ui.layout.hierarchy_order["swatches"][""];
        let first_index =
            root.iter().position(|entry| entry == &crate::pickers::state::HierarchyOrderEntry::RootItem { group: owner.clone(), key: first.clone() }).unwrap();
        assert_eq!(root.get(first_index + 1), Some(&crate::pickers::state::HierarchyOrderEntry::RootItem { group: owner.clone(), key: created.clone() }));
        assert!(root.contains(&crate::pickers::state::HierarchyOrderEntry::RootItem { group: owner, key: second }));
    }

    #[test]
    fn creating_a_tool_preset_inserts_after_the_selected_preset() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("tool.presets.new", json!({"name":"First", "tool":"brush", "options":{}})).unwrap();
        app.ui.presets_ui.browser_selection_snapshot.insert(
            "toolPresets".into(),
            BrowserSelection { targets: vec![SelectionTarget::Item { group: String::new(), path: Vec::new(), key: "First".into() }], ..Default::default() },
        );

        assert!(generic(
            &mut app,
            "toolPresets",
            "tool.presets",
            crate::pickers::adapters::GenericBrowserAdapter::ToolPresets,
            &BrowserAction::New,
            json!({"name":"Second", "tool":"brush", "options":{}})
        ));

        let presets = &app.session.presets.tool_presets;
        let first = presets.iter().position(|preset| preset.name == "First").unwrap();
        assert_eq!(presets.get(first + 1).map(|preset| preset.name.as_str()), Some("Second"));
        assert_eq!(app.ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Second"));
        assert_eq!(app.ui.presets_ui.selected_group.get("toolPresets").map(String::as_str), Some(""));
        assert!(app.ui.presets_ui.selected_group_path.get("toolPresets").is_some_and(Vec::is_empty));
        assert!(app.ui.presets_ui.browser_selection.get("toolPresets").is_none_or(|selected| selected.is_empty()));
        assert!(!app.ui.presets_ui.browser_selection_snapshot.contains_key("toolPresets"));
    }

    #[test]
    fn creating_a_tool_preset_after_multiple_selected_cards_uses_the_last_card_in_index_order() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.presets.tool_presets.clear();
        for name in ["First", "Second", "Third"] {
            app.run("tool.presets.new", json!({"name":name, "tool":"brush", "options":{}})).unwrap();
        }
        app.ui.presets_ui.browser_selection_snapshot.insert(
            "toolPresets".into(),
            BrowserSelection {
                targets: vec![
                    SelectionTarget::Item { group: String::new(), path: Vec::new(), key: "First".into() },
                    SelectionTarget::Item { group: String::new(), path: Vec::new(), key: "Second".into() },
                ],
                ..Default::default()
            },
        );

        assert!(generic(
            &mut app,
            "toolPresets",
            "tool.presets",
            crate::pickers::adapters::GenericBrowserAdapter::ToolPresets,
            &BrowserAction::New,
            json!({"name":"Created", "tool":"brush", "options":{}})
        ));

        let names = app.session.presets.tool_presets.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names, ["First", "Second", "Created", "Third"]);
        assert_eq!(app.ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Created"));
        assert_eq!(app.ui.presets_ui.selected_group.get("toolPresets").map(String::as_str), Some(""));
        assert!(app.ui.presets_ui.browser_selection.get("toolPresets").is_none_or(|selected| selected.is_empty()));
        assert!(!app.ui.presets_ui.browser_selection_snapshot.contains_key("toolPresets"));
    }

    #[test]
    fn creating_an_item_uses_the_last_selected_element_even_when_it_is_a_group() {
        let mut app = empty_gradient_library();
        add_gradient_group(&mut app, "A");
        add_gradient_group(&mut app, "B");
        add_gradient(&mut app, "A", "Selected card");
        add_gradient(&mut app, "B", "Existing card");
        app.ui.presets_ui.browser_selection_snapshot.insert(
            "gradients".into(),
            BrowserSelection {
                targets: vec![SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "Selected card".into() }, SelectionTarget::Group("B".into())],
                ..Default::default()
            },
        );

        assert!(generic(
            &mut app,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::NewNamed("Created".into()),
            json!({}),
        ));

        let group_a = app.session.presets.gradients.iter().find(|group| group.name == "A").unwrap();
        let group_b = app.session.presets.gradients.iter().find(|group| group.name == "B").unwrap();
        assert_eq!(group_a.items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["Selected card"]);
        assert_eq!(group_b.items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["Existing card", "Created"]);
        assert_eq!(app.ui.presets_ui.selected.get("gradients").map(String::as_str), Some("Created"));
        assert_eq!(app.ui.presets_ui.selected_group.get("gradients").map(String::as_str), Some("B"));
        assert!(app.ui.presets_ui.selected_group_path.get("gradients").is_some_and(Vec::is_empty));
        assert!(app.ui.presets_ui.browser_selection.get("gradients").is_none_or(|selected| selected.is_empty()));
        assert!(!app.ui.presets_ui.browser_selection_snapshot.contains_key("gradients"));
    }

    fn empty_gradient_library() -> crate::PhotocraftApp {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for group in app.session.presets.gradients.clone() {
            app.run("gradient.presets.edit", json!({"action":"deleteGroup", "group":group.name})).unwrap();
        }
        app
    }

    fn add_gradient_group(app: &mut crate::PhotocraftApp, name: &str) {
        app.run("gradient.presets.edit", json!({"action":"newGroup", "name":name})).unwrap();
    }

    fn add_gradient(app: &mut crate::PhotocraftApp, group: &str, name: &str) {
        app.run("gradient.presets.new", json!({"group":group, "name":name})).unwrap();
    }

    #[test]
    fn creating_a_folder_with_no_selection_appends_at_root() {
        let mut app = empty_gradient_library();
        add_gradient_group(&mut app, "Existing");
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order("gradients", "", vec![crate::pickers::state::HierarchyOrderEntry::Group("Existing".into())]);

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"][""],
            [crate::pickers::state::HierarchyOrderEntry::Group("Existing".into()), crate::pickers::state::HierarchyOrderEntry::Group("New".into()),]
        );
        assert!(!state.layout.hierarchy_order["gradients"].contains_key("New"));
    }

    #[test]
    fn creating_a_folder_replaces_legacy_selection_and_clears_browser_multi_selection() {
        let mut app = empty_gradient_library();
        let mut state = crate::pickers::state::PresetUi::default();
        state.set_selected_item("gradients", "Old group", &[], "Old card");
        state.select_browser_node("gradients", crate::pickers::browser::path_identity_model::PickerId::from("old-a"), false);
        state.select_browser_node("gradients", crate::pickers::browser::path_identity_model::PickerId::from("old-b"), true);
        state.browser_selection_snapshot.insert("gradients".into(), BrowserSelection::default());

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert!(!state.browser_node_selected("gradients", &crate::pickers::browser::path_identity_model::PickerId::from("old-a")));
        assert!(!state.browser_node_selected("gradients", &crate::pickers::browser::path_identity_model::PickerId::from("old-b")));
        assert!(!state.browser_selection_anchor.contains_key("gradients"));
        assert!(!state.browser_selection_snapshot.contains_key("gradients"));
        assert!(!state.selected.contains_key("gradients"), "the previous card selection should be discarded");
        assert_eq!(state.selected_group.get("gradients").map(String::as_str), Some("New"));
        assert!(state.selected_group_path.get("gradients").is_some_and(Vec::is_empty));
    }

    #[test]
    fn consecutive_folder_creation_uses_the_previously_created_folder_as_the_sibling_anchor() {
        let mut app = empty_gradient_library();
        for name in ["A", "B"] {
            add_gradient_group(&mut app, name);
        }
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order(
            "gradients",
            "",
            vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into()), crate::pickers::state::HierarchyOrderEntry::Group("B".into())],
        );
        state.selected_group.insert("gradients".into(), "A".into());
        state.selected_group_path.insert("gradients".into(), Vec::new());

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("First".into()),
            json!({})
        ));
        assert_eq!(state.selected_group.get("gradients").map(String::as_str), Some("First"));
        assert!(!state.browser_selection_snapshot.contains_key("gradients"));

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("Second".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"][""],
            [
                crate::pickers::state::HierarchyOrderEntry::Group("A".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("First".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("Second".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("B".into()),
            ]
        );
        assert_eq!(state.selected_group.get("gradients").map(String::as_str), Some("Second"));
    }

    #[test]
    fn creating_a_folder_from_one_group_places_it_after_the_group_as_a_sibling() {
        let mut app = empty_gradient_library();
        for name in ["A", "B"] {
            add_gradient_group(&mut app, name);
        }
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order(
            "gradients",
            "",
            vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into()), crate::pickers::state::HierarchyOrderEntry::Group("B".into())],
        );
        state
            .browser_selection_snapshot
            .insert("gradients".into(), BrowserSelection { targets: vec![SelectionTarget::Group("A".into())], ..Default::default() });

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"][""],
            [
                crate::pickers::state::HierarchyOrderEntry::Group("A".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("New".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("B".into()),
            ]
        );
        assert_eq!(state.layout.hierarchy_order["gradients"]["New"], []);
    }

    #[test]
    fn creating_a_folder_from_one_card_places_it_after_the_card_without_moving_it() {
        let mut app = empty_gradient_library();
        add_gradient_group(&mut app, "A");
        add_gradient(&mut app, "A", "First");
        add_gradient(&mut app, "A", "Second");
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order("gradients", "", vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into())]);
        state.layout.set_hierarchy_order(
            "gradients",
            "A",
            vec![crate::pickers::state::HierarchyOrderEntry::Item("First".into()), crate::pickers::state::HierarchyOrderEntry::Item("Second".into())],
        );
        state.browser_selection_snapshot.insert(
            "gradients".into(),
            BrowserSelection { targets: vec![SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "First".into() }], ..Default::default() },
        );

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"]["A"],
            [
                crate::pickers::state::HierarchyOrderEntry::Item("First".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("New".into()),
                crate::pickers::state::HierarchyOrderEntry::Item("Second".into()),
            ]
        );
        assert_eq!(state.layout.hierarchy_order["gradients"]["New"], []);
        assert!(app.session.presets.gradients.iter().any(|group| group.name == "A" && group.items.iter().any(|item| item.name == "First")));
    }

    #[test]
    fn creating_a_folder_from_multi_selection_uses_the_shallowest_common_ancestor_and_lifts_the_first_branch() {
        let mut app = empty_gradient_library();
        for name in ["A", "B", "C"] {
            add_gradient_group(&mut app, name);
        }
        add_gradient(&mut app, "B", "First");
        add_gradient(&mut app, "C", "Second");
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order("gradients", "", vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into())]);
        state.layout.set_hierarchy_order(
            "gradients",
            "A",
            vec![crate::pickers::state::HierarchyOrderEntry::Group("B".into()), crate::pickers::state::HierarchyOrderEntry::Group("C".into())],
        );
        state.layout.set_hierarchy_order("gradients", "B", vec![crate::pickers::state::HierarchyOrderEntry::Item("First".into())]);
        state.layout.set_hierarchy_order("gradients", "C", vec![crate::pickers::state::HierarchyOrderEntry::Item("Second".into())]);
        state.browser_selection_snapshot.insert(
            "gradients".into(),
            BrowserSelection {
                targets: vec![
                    SelectionTarget::Item { group: "B".into(), path: Vec::new(), key: "First".into() },
                    SelectionTarget::Item { group: "C".into(), path: Vec::new(), key: "Second".into() },
                ],
                ..Default::default()
            },
        );

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"]["A"],
            [
                crate::pickers::state::HierarchyOrderEntry::Group("New".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("B".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("C".into()),
            ]
        );
        assert_eq!(
            state.layout.hierarchy_order["gradients"]["New"],
            [crate::pickers::state::HierarchyOrderEntry::Item("First".into()), crate::pickers::state::HierarchyOrderEntry::Item("Second".into()),]
        );
        assert!(
            app.session
                .presets
                .gradients
                .iter()
                .any(|group| group.name == "New" && group.items.iter().map(|item| item.name.as_str()).collect::<Vec<_>>() == ["First", "Second"])
        );
    }

    #[test]
    fn creating_a_folder_from_a_folder_and_a_card_moves_both_into_the_new_folder() {
        let mut app = empty_gradient_library();
        add_gradient_group(&mut app, "A");
        add_gradient_group(&mut app, "B");
        add_gradient(&mut app, "A", "Inside");
        add_gradient(&mut app, "B", "Other");
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order(
            "gradients",
            "",
            vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into()), crate::pickers::state::HierarchyOrderEntry::Group("B".into())],
        );
        state.layout.set_hierarchy_order("gradients", "A", vec![crate::pickers::state::HierarchyOrderEntry::Group("Nested".into())]);
        state.layout.set_hierarchy_order("gradients", "Nested", vec![crate::pickers::state::HierarchyOrderEntry::Item("Inside".into())]);
        state.layout.set_hierarchy_order("gradients", "B", vec![crate::pickers::state::HierarchyOrderEntry::Item("Other".into())]);
        state.browser_selection_snapshot.insert(
            "gradients".into(),
            BrowserSelection {
                targets: vec![
                    SelectionTarget::Folder { group: "A".into(), path: vec!["Nested".into()] },
                    SelectionTarget::Item { group: "B".into(), path: Vec::new(), key: "Other".into() },
                ],
                ..Default::default()
            },
        );

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"][""],
            [
                crate::pickers::state::HierarchyOrderEntry::Group("New".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("A".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("B".into()),
            ]
        );
        assert!(state.layout.hierarchy_order.get("gradients").and_then(|orders| orders.get("A")).is_none_or(Vec::is_empty));
        assert_eq!(
            state.layout.hierarchy_order["gradients"]["New"],
            [crate::pickers::state::HierarchyOrderEntry::Group("Nested".into()), crate::pickers::state::HierarchyOrderEntry::Item("Other".into()),]
        );
        assert_eq!(state.layout.hierarchy_order["gradients"]["Nested"], [crate::pickers::state::HierarchyOrderEntry::Item("Inside".into())]);
        assert!(app.session.presets.gradients.iter().any(|group| group.name == "New" && group.items.iter().any(|item| item.name == "Other")));
    }

    #[test]
    fn creating_a_folder_from_a_selected_folder_and_its_descendant_moves_the_ancestor_only() {
        let mut app = empty_gradient_library();
        add_gradient_group(&mut app, "A");
        add_gradient(&mut app, "A", "Inside");
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order("gradients", "", vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into())]);
        state.layout.set_hierarchy_order("gradients", "A", vec![crate::pickers::state::HierarchyOrderEntry::Group("Nested".into())]);
        state.layout.set_hierarchy_order("gradients", "Nested", vec![crate::pickers::state::HierarchyOrderEntry::Item("Inside".into())]);
        state.browser_selection_snapshot.insert(
            "gradients".into(),
            BrowserSelection {
                targets: vec![
                    SelectionTarget::Folder { group: "A".into(), path: vec!["Nested".into()] },
                    SelectionTarget::Item { group: "A".into(), path: vec!["Nested".into()], key: "Inside".into() },
                ],
                ..Default::default()
            },
        );

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(state.layout.hierarchy_order["gradients"]["A"], [crate::pickers::state::HierarchyOrderEntry::Group("New".into())]);
        assert_eq!(state.layout.hierarchy_order["gradients"]["New"], [crate::pickers::state::HierarchyOrderEntry::Group("Nested".into())]);
        assert_eq!(state.layout.hierarchy_order["gradients"]["Nested"], [crate::pickers::state::HierarchyOrderEntry::Item("Inside".into())]);
        assert!(app.session.presets.gradients.iter().any(|group| group.name == "A" && group.items.iter().any(|item| item.name == "Inside")));
    }

    #[test]
    fn creating_a_folder_after_an_empty_nested_folder_preserves_its_sibling_position() {
        let mut app = empty_gradient_library();
        add_gradient_group(&mut app, "A");
        let mut state = crate::pickers::state::PresetUi::default();
        state.layout.set_hierarchy_order("gradients", "", vec![crate::pickers::state::HierarchyOrderEntry::Group("A".into())]);
        state.layout.set_hierarchy_order(
            "gradients",
            "A",
            vec![crate::pickers::state::HierarchyOrderEntry::Group("Empty".into()), crate::pickers::state::HierarchyOrderEntry::Group("Following".into())],
        );
        state.browser_selection_snapshot.insert(
            "gradients".into(),
            BrowserSelection { targets: vec![SelectionTarget::Folder { group: "A".into(), path: vec!["Empty".into()] }], ..Default::default() },
        );

        assert!(super::generic_with_state(
            &mut app,
            &mut state,
            "gradients",
            "gradient.presets",
            crate::pickers::adapters::GenericBrowserAdapter::Gradients,
            &BrowserAction::CreateGroup("New".into()),
            json!({})
        ));

        assert_eq!(
            state.layout.hierarchy_order["gradients"]["A"],
            [
                crate::pickers::state::HierarchyOrderEntry::Group("Empty".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("New".into()),
                crate::pickers::state::HierarchyOrderEntry::Group("Following".into()),
            ]
        );
        assert!(state.layout.hierarchy_order["gradients"]["New"].is_empty());
    }
}
