//! #14291: Edit › Presets › Preset Manager renames and deletes custom shapes by index. Two custom shapes can share a
//! name, so the Shapes panel's selection and the Custom Shape tool's shape are keyed by group and position; a delete
//! there moves the shapes after it up a place, and both keys follow their shapes as the panel's own delete does.

use craft::ui::patterns::presets::PresetEvent;
use photocraft_engine::presets::shapes::{CUSTOM_GROUP, all_groups};
use serde_json::json;

use super::run_event;
use crate::PhotocraftApp;
use crate::panels::preset_browser::{SHAPES, shape_keys};

/// An app with three custom shapes named "TriS": a triangle, a square, then a pentagon.
fn app_three() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let outlines = [
        json!([[10, 10], [90, 10], [50, 80]]),
        json!([[100, 100], [200, 100], [200, 200], [100, 200]]),
        json!([[10, 10], [90, 10], [120, 60], [50, 100], [0, 60]]),
    ];
    for knots in outlines {
        app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": "TriS"})).unwrap();
    }
    app
}

/// The panel keys of the custom group.
fn custom_keys(app: &PhotocraftApp) -> Vec<String> {
    let groups = all_groups(&app.session);
    let at = groups.iter().position(|g| g.name == CUSTOM_GROUP).unwrap();
    shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session)).swap_remove(at)
}

/// The knots of each custom shape.
fn library(app: &PhotocraftApp) -> Vec<usize> {
    photocraft_engine::edit_menu_cmds::custom_shapes(&app.session).iter().map(|c| c.path.subpaths.iter().map(|sp| sp.knots.len()).sum()).collect()
}

/// Deleting the first of three "TriS" in the Preset Manager keeps the selection on the second and the tool on the
/// third, under their new keys, instead of moving each to the shape now at its old place.
#[test]
fn a_manager_delete_keeps_the_chosen_shapes() {
    let mut app = app_three();
    let keys = custom_keys(&app);
    assert_eq!(keys.len(), 3);
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), keys[1].clone());
    app.ui.presets_ui.custom_shape = keys[2].clone();
    run_event(&mut app, "customShapes", PresetEvent::Delete(0));
    assert_eq!(library(&app), [4, 5]);
    let keys = custom_keys(&app);
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), Some(&keys[0]), "the selection stays on the square");
    assert_eq!(app.ui.presets_ui.custom_shape, keys[1], "the tool stays on the pentagon");
}

/// Deleting the chosen shape in the Preset Manager clears the selection and the tool's choice instead of moving them
/// to the next shape of that name.
#[test]
fn a_manager_delete_of_the_chosen_shape_clears_it() {
    let mut app = app_three();
    let keys = custom_keys(&app);
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), keys[1].clone());
    app.ui.presets_ui.custom_shape = keys[1].clone();
    run_event(&mut app, "customShapes", PresetEvent::Delete(1));
    assert_eq!(library(&app), [3, 5]);
    assert_eq!(app.ui.presets_ui.selected.get(SHAPES.id), None);
    assert!(app.ui.presets_ui.custom_shape.is_empty(), "cleared, not {:?}", app.ui.presets_ui.custom_shape);
}

/// Renaming the second "TriS" in the Preset Manager makes its name unique: the selection on it and the tool on the
/// third follow under their new keys.
#[test]
fn a_manager_rename_rekeys_the_chosen_shapes() {
    let mut app = app_three();
    let keys = custom_keys(&app);
    app.ui.presets_ui.selected.insert(SHAPES.id.into(), keys[1].clone());
    app.ui.presets_ui.custom_shape = keys[2].clone();
    run_event(&mut app, "customShapes", PresetEvent::rename(1, "Square"));
    let keys = custom_keys(&app);
    assert_eq!(keys[1], "Square");
    // The selection keeps a defined shape by its group and position also while its name is unique (#30929).
    let selected = app.ui.presets_ui.selected.get(SHAPES.id).cloned().unwrap();
    let groups = photocraft_engine::presets::shapes::all_groups(&app.session);
    let has_custom = photocraft_engine::presets::shapes::has_custom_shapes(&app.session);
    assert_ne!(selected, "Square");
    assert_eq!(crate::panels::preset_browser::shape_at(&groups, has_custom, &selected), crate::panels::preset_browser::shape_at(&groups, has_custom, "Square"));
    let named = crate::panels::preset_browser::shape_ref(&selected, true);
    assert_eq!(
        (named["preset"].as_str(), named["group"].as_str(), named["position"].as_u64()),
        (Some("Square"), Some(photocraft_engine::presets::shapes::CUSTOM_GROUP), Some(1)),
        "the selection keeps the square's group and position"
    );
    assert_eq!(app.ui.presets_ui.custom_shape, keys[2]);
}

/// autocraft-bot: a Preset Manager rename or delete of the tool preset the Tool Presets panel has selected moves or
/// clears that selection, as the panel's own rename and delete do.
#[test]
fn a_manager_rename_or_delete_of_the_selected_tool_preset_updates_the_panel_selection() {
    use crate::panels::preset_browser::TOOL_PRESETS;
    use photocraft_engine::presets::PresetsExt as _;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let names = |app: &PhotocraftApp| app.session.presets().tool_presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let first = names(&app)[0].clone();
    app.ui.presets_ui.selected.insert(TOOL_PRESETS.id.into(), first);
    run_event(&mut app, "tools", PresetEvent::rename(0, "Wide Frame"));
    assert_eq!(names(&app)[0], "Wide Frame");
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("Wide Frame"), "the selection follows the rename");
    // A preset other than the selected one leaves it alone.
    run_event(&mut app, "tools", PresetEvent::rename(1, "Other Name"));
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id).map(String::as_str), Some("Wide Frame"));
    run_event(&mut app, "tools", PresetEvent::Delete(0));
    assert_eq!(app.ui.presets_ui.selected.get(TOOL_PRESETS.id), None, "the selection is cleared by the delete");
}

/// Two tool presets named "Ink": a Preset Manager rename of the selected one, the first or the second, moves the
/// selection to the renamed row; a delete of it clears the selection, though the other "Ink" is still there.
#[test]
fn a_manager_rename_or_delete_of_the_selected_same_named_tool_preset_follows_the_row() {
    use crate::panels::preset_browser::TOOL_PRESETS;
    use crate::panels::preset_panels::tool_presets::{remember_selection, row_key};
    use photocraft_engine::presets::{PresetsExt as _, tools::ToolPreset};
    let app_two = || {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.session.presets_mut().tool_presets =
            [20, 80].map(|size| ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": size}) }).into();
        app
    };
    let selected = |app: &PhotocraftApp| app.ui.presets_ui.selected.get(TOOL_PRESETS.id).cloned();
    let sizes = |app: &PhotocraftApp| app.session.presets().tool_presets.iter().map(|p| (p.name.clone(), p.options["size"].clone())).collect::<Vec<_>>();

    let mut app = app_two();
    remember_selection(&mut app, &row_key("Ink", 1));
    run_event(&mut app, "tools", PresetEvent::rename(1, "Fog"));
    assert_eq!(sizes(&app), [("Fog".into(), json!(80)), ("Ink".into(), json!(20))], "a rename moves the row to its name's place");
    assert_eq!(selected(&app).as_deref(), Some("Fog"), "the second Ink's selection follows its rename");

    let mut app = app_two();
    remember_selection(&mut app, &row_key("Ink", 0));
    run_event(&mut app, "tools", PresetEvent::rename(0, "Fog"));
    assert_eq!(sizes(&app), [("Fog".into(), json!(20)), ("Ink".into(), json!(80))]);
    assert_eq!(selected(&app).as_deref(), Some("Fog"), "the first Ink's selection follows its rename");

    let mut app = app_two();
    remember_selection(&mut app, &row_key("Ink", 1));
    run_event(&mut app, "tools", PresetEvent::rename(0, "Fog"));
    crate::panels::preset_panels::tool_presets::reconcile_selection(&mut app);
    assert_eq!(selected(&app).as_deref(), Some("Ink"), "a rename of the other Ink leaves the selection on the second");

    let mut app = app_two();
    remember_selection(&mut app, &row_key("Ink", 1));
    run_event(&mut app, "tools", PresetEvent::Delete(1));
    assert_eq!(selected(&app), None, "the delete of the selected Ink clears the selection, though the other Ink stays");
}
