use super::super::brush_engine_adapter::{project_brush_browser, preview_identity, root_group_key};
use super::super::brush_engine_adapter::brush_item_move_action;
use photocraft_engine::paint::BrushPreset;

#[test]
fn default_brush_cards_show_tip_and_size_without_a_stroke_preview() {
    let view = crate::pickers::state::BrushPickerView::default();
    assert!(view.show_tip);
    assert!(!view.show_stroke);
    assert!(view.show_name);

    let size = super::brush_picker_card_size(&view);
    assert!(size.y > 40.0 + 14.0, "card reserves rows below the tip for size and name: {size:?}");
}

#[test]
fn append_default_browser_action_reaches_the_brush_adapter() {
    let actions = super::browser_actions_to_actions_for_panel(
        &[],
        "brushes",
        vec![crate::pickers::browser::asset_browser::BrowserAction::AppendDefault],
        None,
    );
    assert_eq!(actions, [super::Action::AppendDefault]);
}

#[test]
fn append_default_action_runs_the_engine_command_from_the_picker() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let before = app.session.tools.presets.len();
    super::apply(&mut app, vec![super::Action::AppendDefault]);

    assert_eq!(app.session.tools.presets.len(), before + photocraft_engine::paint::presets::builtin().len());
    assert!(app.session.tools.presets.iter().any(|preset| preset.group == "General 1"));
    assert!(!app.ui.status_error);
}

fn preset(name: &str, group: &str, folder: &[&str]) -> BrushPreset {
    let mut preset = photocraft_engine::Session::new().tools.presets[0].clone();
    preset.name = name.into();
    preset.group = group.into();
    preset.folder = folder.iter().map(|part| (*part).to_owned()).collect();
    preset
}

#[test]
fn new_brush_position_is_after_selected_item_at_group_end_or_at_ungrouped_root_end() {
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};
    use crate::pickers::adapters::brush_engine_adapter::new_preset_destination;

    let presets = vec![
        preset("Pen A", "Pens", &[]),
        preset("Ink", "Pens", &["Fine"]),
        preset("Pen B", "Pens", &[]),
        preset("Marker", "Markers", &[]),
        preset("Loose", "", &[]),
        preset("Loose 2", "", &[]),
    ];
    let mut state = crate::pickers::state::PresetUi::default();
    let projection = project_brush_browser(&presets, &mut state, "brushes");

    let group_selection = BrowserSelection { targets: vec![SelectionTarget::Group(root_group_key("Pens"))], ..Default::default() };
    assert_eq!(new_preset_destination(&presets, &mut state, "brushes", Some(&group_selection)), ("Pens".into(), Vec::new(), 3));

    let ink = presets.iter().find(|preset| preset.name == "Ink").expect("selected brush");
    let folder = projection.containers.values().find(|container| container.engine_group == "Pens" && container.folder == vec!["Fine".to_owned()])
        .expect("selected brush folder");
    let brush_selection = BrowserSelection {
        targets: vec![SelectionTarget::Item { group: folder.key.clone(), path: Vec::new(), key: ink.name.clone() }],
        ..Default::default()
    };
    assert_eq!(new_preset_destination(&presets, &mut state, "brushes", Some(&brush_selection)), ("Pens".into(), vec!["Fine".into()], 2));

    assert_eq!(new_preset_destination(&presets, &mut state, "brushes", None), (String::new(), Vec::new(), 2));
}

#[test]
fn creating_from_each_brush_selection_context_uses_the_computed_position() {
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};

    let presets = vec![
        preset("Pen A", "Pens", &[]),
        preset("Ink", "Pens", &["Fine"]),
        preset("Pen B", "Pens", &[]),
        preset("Marker", "Markers", &[]),
        preset("Loose", "", &[]),
        preset("Loose 2", "", &[]),
    ];
    let mut group_state = crate::pickers::state::PresetUi::default();
    let group_projection = project_brush_browser(&presets, &mut group_state, "brushes");
    let fine = group_projection.containers.values().find(|container| container.engine_group == "Pens" && container.folder == vec!["Fine".to_owned()])
        .expect("Fine folder");

    let cases = [
        (
            "selected group",
            Some(BrowserSelection { targets: vec![SelectionTarget::Group(root_group_key("Pens"))], ..Default::default() }),
            "Pens",
            Vec::new(),
        ),
        (
            "selected brush",
            Some(BrowserSelection {
                targets: vec![SelectionTarget::Item { group: fine.key.clone(), path: Vec::new(), key: "Ink".into() }],
                ..Default::default()
            }),
            "Pens",
            vec!["Fine".to_owned()],
        ),
        ("nothing selected", None, "", Vec::new()),
    ];

    for (context, selection, group, folder) in cases {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.tools.presets = presets.clone();
        if let Some(selection) = selection {
            app.ui.presets_ui.browser_selection_snapshot.insert("brushes".into(), selection);
        }
        crate::brush_preset_dialog::open(&mut app, None);
        let fields = app.ui.dialogs.last().map(|dialog| dialog.fields.clone()).expect("new brush preview dialog");
        assert_eq!(fields.get("__insertGroup").and_then(serde_json::Value::as_str), Some(group), "{context}");
        assert_eq!(fields.get("__insertFolder").and_then(serde_json::Value::as_array).map(|parts| parts.iter().filter_map(serde_json::Value::as_str).collect::<Vec<_>>()),
            Some(folder.iter().map(String::as_str).collect()), "{context}");
        let new_name = fields.get("name").and_then(serde_json::Value::as_str).expect("suggested brush name").to_owned();
        crate::brush_preset_dialog::confirm(&mut app, &fields).expect("save and move the new brush");

        let actual = app.session.tools.presets.iter().filter(|preset| preset.group == group).map(|preset| preset.name.clone()).collect::<Vec<_>>();
        let expected = match context {
            "selected group" => vec!["Pen A".into(), "Ink".into(), "Pen B".into(), new_name],
            "selected brush" => vec!["Pen A".into(), "Ink".into(), new_name, "Pen B".into()],
            _ => vec!["Loose".into(), "Loose 2".into(), new_name],
        };
        assert_eq!(actual, expected, "{context}");
    }
}

#[test]
fn folders_project_as_shared_group_views_and_items_keep_name_keys() {
    let presets = vec![preset("Ink", "Pens", &["Fine"]), preset("Marker", "Pens", &["Fine"]), preset("Pencil", "Pens", &[])];
    let mut state = crate::pickers::state::PresetUi::default();
    let projection = project_brush_browser(&presets, &mut state, "brushes");

    let folder = projection.groups.iter().find(|group| group.label == "Fine").expect("nested folder group");
    assert!(!folder.root_only);
    assert_eq!(folder.items.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(), vec!["Ink", "Marker"]);
    assert_eq!(preview_identity(&presets[0]), "Ink");
    assert!(projection.groups.iter().any(|group| group.label == "Pens" && group.items.iter().any(|item| item.key == "Pencil")));
}

#[test]
fn empty_group_is_persisted_in_shared_layout_and_reprojected() {
    let mut state = crate::pickers::state::PresetUi::default();
    let empty_key = root_group_key("Empty");
    let pens_key = root_group_key("Pens");
    let folder_key = super::super::brush_engine_adapter::group_view_key("Pens", &["Fine".to_owned()]);
    state.set_hierarchy_order("brushes", "", vec![
        crate::pickers::state::HierarchyOrderEntry::Group(empty_key.clone()),
        crate::pickers::state::HierarchyOrderEntry::Group(pens_key.clone()),
    ]);
    state.set_hierarchy_order("brushes", &pens_key, vec![crate::pickers::state::HierarchyOrderEntry::Group(folder_key.clone())]);

    let projection = project_brush_browser(&[], &mut state, "brushes");
    assert!(projection.groups.iter().any(|group| group.name == empty_key && group.label == "Empty" && group.items.is_empty()));
    assert!(projection.groups.iter().any(|group| group.name == folder_key && group.label == "Fine" && group.items.is_empty()));

    let encoded = serde_json::to_value(&state).unwrap();
    let mut restored: crate::pickers::state::PresetUi = serde_json::from_value(encoded).unwrap();
    let restored_projection = project_brush_browser(&[], &mut restored, "brushes");
    assert!(restored_projection.groups.iter().any(|group| group.name == empty_key && group.items.is_empty()));
    assert!(restored_projection.groups.iter().any(|group| group.name == folder_key && group.items.is_empty()));
}

#[test]
fn item_move_resolves_folder_container_and_before_anchor() {
    let presets = vec![preset("First", "Pens", &["Fine"]), preset("Second", "Pens", &["Fine"]), preset("Other", "Pens", &[])];
    let mut state = crate::pickers::state::PresetUi::default();
    let projection = project_brush_browser(&presets, &mut state, "brushes");
    let folder = projection.containers.values().find(|container| container.engine_group == "Pens" && container.folder == vec!["Fine".to_owned()])
        .expect("folder container");
    let groups = projection.groups.clone();
    let action = brush_item_move_action("brushes", &projection, &groups, "Other", &folder.key, 1).unwrap();
    assert!(matches!(action, super::Action::MoveItem { name, destination, before, .. }
        if name == "Other" && destination.engine_group == "Pens" && destination.folder == ["Fine"] && before.as_deref() == Some("Second")));
}
