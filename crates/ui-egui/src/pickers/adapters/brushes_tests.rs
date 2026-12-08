use super::super::brush_engine_adapter::brush_item_move_action;
use super::super::brush_engine_adapter::{preview_identity, project_brush_browser, root_group_key};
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
    let actions = super::browser_actions_to_actions_for_panel(&[], "brushes", vec![crate::pickers::browser::asset_browser::BrowserAction::AppendDefault], None);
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
    use crate::pickers::adapters::brush_engine_adapter::new_preset_destination;
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};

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
    let folder = projection
        .containers
        .values()
        .find(|container| container.engine_group == "Pens" && container.folder == vec!["Fine".to_owned()])
        .expect("selected brush folder");
    let brush_selection =
        BrowserSelection { targets: vec![SelectionTarget::Item { group: folder.key.clone(), path: Vec::new(), key: ink.name.clone() }], ..Default::default() };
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
    let fine = group_projection
        .containers
        .values()
        .find(|container| container.engine_group == "Pens" && container.folder == vec!["Fine".to_owned()])
        .expect("Fine folder");

    let cases = [
        ("selected group", Some(BrowserSelection { targets: vec![SelectionTarget::Group(root_group_key("Pens"))], ..Default::default() }), "Pens", Vec::new()),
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
        assert_eq!(
            fields
                .get("__insertFolder")
                .and_then(serde_json::Value::as_array)
                .map(|parts| parts.iter().filter_map(serde_json::Value::as_str).collect::<Vec<_>>()),
            Some(folder.iter().map(String::as_str).collect()),
            "{context}"
        );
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
fn brush_card_drag_moves_a_preset_between_groups_through_the_real_picker_ui() {
    use egui::{Event, Modifiers, PointerButton, vec2};
    use egui_kittest::{Harness, kittest::Queryable};

    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let groups = super::browser_groups(&app.session.tools.presets, &mut app.ui.presets_ui, "brushes");
    let source_group = groups.iter().find(|group| !group.items.is_empty()).expect("a brush source group");
    let target_group =
        groups.iter().find(|group| group.name != source_group.name && group.items.len() >= 2).expect("a different brush destination group with two cards");
    let source_name = source_group.items[0].name.clone();
    let source_key = source_group.items[0].key.clone();
    let source_group_name = source_group.name.clone();
    let target_group_name = target_group.label.clone();
    let target_item_names = [target_group.items[0].name.clone(), target_group.items[1].name.clone()];
    app.ui
        .presets_ui
        .layout
        .expanded_groups
        .extend(groups.iter().map(|group| format!("brushes/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    app.ui.presets_ui.layout.group_expansion_version = 1;

    let mut harness = Harness::builder().with_size(vec2(620.0, 760.0)).build_ui_state(
        |ui, app: &mut crate::PhotocraftApp| {
            let actions =
                super::preset_list(ui, &app.session.tools.presets, app.session.tools.current_preset.as_deref(), &mut app.ui.presets_ui, super::PANEL_LIST);
            super::apply(app, actions);
        },
        app,
    );
    crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
    harness.run_steps(4);

    let from = harness.get_by_label(&source_name).rect().center();
    let first_target = harness.get_by_label(&target_item_names[0]).rect();
    let second_target = harness.get_by_label(&target_item_names[1]).rect();
    assert!((first_target.center().y - second_target.center().y).abs() < 0.5, "the destination cards must share a row");
    let to = egui::pos2((first_target.right() + second_target.left()) * 0.5, first_target.center().y);
    harness.event(Event::PointerMoved(from));
    harness.run_steps(1);
    harness.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    harness.run_steps(1);
    for step in 1..=8 {
        harness.event(Event::PointerMoved(from + (to - from) * (step as f32 / 8.0)));
        harness.run_steps(1);
    }
    harness.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    harness.run_steps(3);

    let moved = harness.state().session.tools.presets.iter().find(|preset| preset.name == source_key).expect("the dragged brush remains in the library");
    assert_eq!(moved.group, target_group_name, "the brush should move from {source_group_name} into the destination group");
    let destination_order =
        harness.state().session.tools.presets.iter().filter(|preset| preset.group == target_group_name).map(|preset| preset.name.as_str()).collect::<Vec<_>>();
    assert_eq!(destination_order.iter().position(|name| *name == target_item_names[0]), Some(0));
    assert_eq!(
        destination_order.iter().position(|name| *name == source_key),
        Some(1),
        "the brush should be inserted between the destination group's first two cards"
    );
    assert_eq!(destination_order.iter().position(|name| *name == target_item_names[1]), Some(2));
}

#[test]
fn empty_group_is_persisted_in_shared_layout_and_reprojected() {
    let mut state = crate::pickers::state::PresetUi::default();
    let empty_key = root_group_key("Empty");
    let pens_key = root_group_key("Pens");
    let folder_key = super::super::brush_engine_adapter::group_view_key("Pens", &["Fine".to_owned()]);
    state.layout.set_hierarchy_order(
        "brushes",
        "",
        vec![crate::pickers::state::HierarchyOrderEntry::Group(empty_key.clone()), crate::pickers::state::HierarchyOrderEntry::Group(pens_key.clone())],
    );
    state.layout.set_hierarchy_order("brushes", &pens_key, vec![crate::pickers::state::HierarchyOrderEntry::Group(folder_key.clone())]);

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
    let folder = projection
        .containers
        .values()
        .find(|container| container.engine_group == "Pens" && container.folder == vec!["Fine".to_owned()])
        .expect("folder container");
    let groups = projection.groups.clone();
    let action = brush_item_move_action("brushes", &projection, &groups, "Other", &folder.key, 1).unwrap();
    assert!(matches!(action, super::Action::MoveItem { name, destination, before, .. }
        if name == "Other" && destination.engine_group == "Pens" && destination.folder == ["Fine"] && before.as_deref() == Some("Second")));
}
