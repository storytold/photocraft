//! #31553: Alt-clicking the Paths panel's Fill, Make Work Path or Create New Path footer buttons,
//! or choosing Fill Path… or Make Selection… from a row's menu, opens its options dialog. Plain
//! clicks and Duplicate Path… keep running at once.

use craft::draw::ui::paths::{PathsCommands, PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::dialog::{DialogId, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;

use super::paths_panel::apply;
use super::*;
use crate::dialogs::testing;
use crate::direct_select::PathRef;
use crate::new_layer_ui::testing::set;

/// A document with a paintable layer, a selection over x 4..20, and a saved path literally named
/// "layer" over x 24..56 (plus a Work Path over x 4..20 so row targeting is distinguishable).
fn app_with_saved_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.session.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let saved_path = json!({"subpaths": [{"closed": true, "knots": [[24, 8], [56, 8], [56, 56], [24, 56]]}]});
    app.session.execute("path.set", json!({"name": "layer", "saved": true, "path": saved_path})).unwrap();
    let work_path = json!({"subpaths": [{"closed": true, "knots": [[4, 8], [20, 8], [20, 56], [4, 56]]}]});
    app.session.execute("path.set", json!({"name": "work", "path": work_path})).unwrap();
    app.session.execute("select.rect", json!({"x": 4, "y": 8, "width": 16, "height": 48})).unwrap();
    app.sync_views();
    app
}

fn open_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.stack().ids().find(|id| app.framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some())
}

fn dialog_key(app: &PhotocraftApp, id: DialogId) -> &str {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().key().unwrap()
}

fn dialog_text(app: &PhotocraftApp, id: DialogId, field: &str) -> Option<String> {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text(field).map(str::to_owned)
}

fn pixel_alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    layer.surface().unwrap().pixel(x, y)[3]
}

fn selection_x_bounds(app: &PhotocraftApp) -> Option<(i32, i32)> {
    let b = app.session.active().unwrap().doc.selection.as_ref()?.content_bounds();
    Some((b.x0, b.x1))
}

#[test]
fn alt_click_fill_opens_fill_path_dialog_and_plain_click_runs_directly() {
    let mut app = app_with_saved_layer();
    app.session.execute("select.deselect", json!({})).unwrap();
    app.sync_views();
    let steps = app.session.active().unwrap().history.past_len();

    // Alt+click opens Fill Path dialog without mutating the document.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Fill, vec![PathRef::Saved(0)], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Alt+click Fill opens Fill Path dialog");
    assert_eq!(dialog_key(&app, id), "path.fill");
    assert_eq!(pixel_alpha(&app, 40, 32), 0.0, "nothing filled before OK");

    // Cancel leaves pixels and history untouched.
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(open_dialog(&app), None);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    assert_eq!(pixel_alpha(&app, 40, 32), 0.0);

    // Re-open with Alt+click and confirm: fills the saved path named "layer" (x 24..56).
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Fill, vec![PathRef::Saved(0)], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Fill Path dialog is open");
    testing::confirm(&mut app, id).unwrap();
    assert!(pixel_alpha(&app, 40, 32) > 0.0, "saved path 'layer' was filled");
    assert_eq!(pixel_alpha(&app, 10, 32), 0.0, "work path region stayed untouched");

    // Plain click fills immediately without opening a dialog.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::Fill, vec![PathRef::Work], Mods::NONE));
    assert_eq!(open_dialog(&app), None);
    assert!(pixel_alpha(&app, 10, 32) > 0.0, "plain click filled Work Path directly");
}

#[test]
fn alt_click_work_path_opens_make_work_path_dialog_and_plain_click_runs_directly() {
    let mut app = app_with_saved_layer();
    app.session.execute("path.delete", json!({"name": "work"})).unwrap();
    app.sync_views();
    assert!(app.session.active().unwrap().doc.work_path.is_none());
    let steps = app.session.active().unwrap().history.past_len();

    // Alt+click opens Make Work Path dialog; Cancel changes nothing.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::WorkPath, vec![], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Alt+click Make Work Path opens dialog");
    assert_eq!(dialog_key(&app, id), "select.toWorkPath");
    assert!(app.session.active().unwrap().doc.work_path.is_none());

    testing::cancel(&mut app, id).unwrap();
    assert_eq!(open_dialog(&app), None);
    assert!(app.session.active().unwrap().doc.work_path.is_none());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);

    // Re-open with Alt+click and confirm: creates Work Path.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::WorkPath, vec![], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Make Work Path dialog is open");
    testing::confirm(&mut app, id).unwrap();
    assert!(app.session.active().unwrap().doc.work_path.is_some());

    // Plain click runs directly without opening a dialog.
    app.session.execute("path.delete", json!({"name": "work"})).unwrap();
    app.session.execute("select.rect", json!({"x": 4, "y": 8, "width": 16, "height": 48})).unwrap();
    app.sync_views();
    apply(&mut app, PathsEvent::footer(PathsFooterButton::WorkPath, vec![], Mods::NONE));
    assert_eq!(open_dialog(&app), None);
    assert!(app.session.active().unwrap().doc.work_path.is_some());
}

#[test]
fn alt_click_new_path_suggests_next_free_name_and_creates_typed_path() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    let steps = app.session.active().unwrap().history.past_len();

    // With no saved paths, Alt+click suggests "Path 1"; Cancel changes nothing.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Alt+click New Path opens dialog");
    assert_eq!(dialog_key(&app, id), "path.set");
    assert_eq!(dialog_text(&app, id, "name").as_deref(), Some("Path 1"));

    testing::cancel(&mut app, id).unwrap();
    assert_eq!(open_dialog(&app), None);
    assert!(app.session.active().unwrap().doc.paths.is_empty());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);

    // Create "Path 1" and "Path 2" via plain click (no dialog).
    apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::NONE));
    assert_eq!(open_dialog(&app), None);
    apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::NONE));
    assert_eq!(open_dialog(&app), None);
    let names: Vec<_> = app.session.active().unwrap().doc.paths.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["Path 1", "Path 2"]);

    // With "Path 1" and "Path 2" present, Alt+click suggests "Path 3".
    apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("New Path dialog is open");
    assert_eq!(dialog_text(&app, id, "name").as_deref(), Some("Path 3"));

    // Typing a custom name and confirming creates and targets that path in one "New Path" step.
    set(&mut app, id, "name", json!("Outline")).unwrap();
    let before = app.session.active().unwrap().history.past_len();
    testing::confirm(&mut app, id).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some("New Path"));
    let names: Vec<_> = st.doc.paths.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["Path 1", "Path 2", "Outline"]);
    assert_eq!(app.ui.selected_path.as_deref(), Some("Outline"));
}

#[test]
fn row_menu_fill_path_and_make_selection_open_dialogs_for_saved_path_named_layer() {
    let mut app = app_with_saved_layer();
    app.session.execute("select.deselect", json!({})).unwrap();
    app.sync_views();
    let steps = app.session.active().unwrap().history.past_len();

    // Row menu Fill Path… on saved path "layer" opens Fill Path dialog.
    apply(&mut app, PathsEvent::command(PathsCommands::FillPath, Some(PathRef::Saved(0))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("row menu Fill Path opens dialog");
    assert_eq!(dialog_key(&app, id), "path.fill");
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);

    apply(&mut app, PathsEvent::command(PathsCommands::FillPath, Some(PathRef::Saved(0))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("row menu Fill Path opens dialog");
    testing::confirm(&mut app, id).unwrap();
    assert!(pixel_alpha(&app, 40, 32) > 0.0, "row menu Fill Path filled saved path 'layer'");
    assert_eq!(pixel_alpha(&app, 10, 32), 0.0, "work path region stayed untouched");

    // Row menu Make Selection… on saved path "layer" opens Make Selection dialog on New Selection ("replace"),
    // even while an existing selection over x 4..20 is active.
    app.session.execute("select.rect", json!({"x": 4, "y": 8, "width": 16, "height": 48})).unwrap();
    app.sync_views();
    let before = app.session.active().unwrap().history.past_len();
    apply(&mut app, PathsEvent::command(PathsCommands::MakeSelection, Some(PathRef::Saved(0))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("row menu Make Selection opens dialog");
    assert_eq!(dialog_key(&app, id), "path.toSelection");
    assert_eq!(dialog_text(&app, id, "mode").as_deref(), Some("replace"), "starts on New Selection");
    assert_eq!(selection_x_bounds(&app), Some((4, 20)), "selection unchanged before OK");

    testing::cancel(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
    assert_eq!(selection_x_bounds(&app), Some((4, 20)));

    apply(&mut app, PathsEvent::command(PathsCommands::MakeSelection, Some(PathRef::Saved(0))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("row menu Make Selection opens dialog");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(selection_x_bounds(&app), Some((24, 56)), "Make Selection replaced selection with saved path 'layer'");
}

#[test]
fn row_menu_duplicate_path_keeps_duplicating_without_a_dialog() {
    let mut app = app_with_saved_layer();
    apply(&mut app, PathsEvent::command(PathsCommands::DuplicatePath, Some(PathRef::Saved(0))));
    assert_eq!(open_dialog(&app), None, "Duplicate Path runs directly without a dialog");
    let names: Vec<_> = app.session.active().unwrap().doc.paths.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["layer", "layer copy"]);
}

#[test]
fn new_path_dialog_supports_saved_layer_name_and_rejects_empty_or_duplicate() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();

    // Creating a saved path literally named "layer" works even on a pixel-only document.
    apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::ALT));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("New Path dialog is open");
    set(&mut app, id, "name", json!("layer")).unwrap();
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.paths.len(), 1);
    assert_eq!(app.session.active().unwrap().doc.paths[0].name, "layer");
    assert_eq!(app.ui.selected_path.as_deref(), Some("layer"));
    assert!(app.ui.selected_path_saved, "saved path named 'layer' is marked saved");

    // Empty name and duplicate name are refused without changing the document; the reserved Work Path names get
    // their own refusal, not the one that asks for a name.
    for bad in ["", "   ", "work", "WORK", "Work Path", "layer"] {
        let before = app.session.active().unwrap().history.past_len();
        apply(&mut app, PathsEvent::footer(PathsFooterButton::New, vec![], Mods::ALT));
        testing::show(&mut app);
        let id = open_dialog(&app).expect("New Path dialog is open");
        set(&mut app, id, "name", json!(bad)).unwrap();
        let refusal = testing::confirm(&mut app, id).expect_err(&format!("{bad:?} must be refused"));
        match bad {
            "" | "   " => assert!(refusal.contains("Enter a name"), "{bad:?}: {refusal}"),
            "work" | "WORK" | "Work Path" => {
                assert!(refusal.contains("reserved for the Work Path"), "{bad:?}: {refusal}");
                assert!(!refusal.contains("Enter a name for the new path."), "{bad:?}: {refusal}");
            }
            _ => assert!(refusal.contains("already exists"), "{bad:?}: {refusal}"),
        }
        assert_eq!(app.session.active().unwrap().history.past_len(), before);
        testing::cancel(&mut app, id).unwrap();
    }
}

#[test]
fn row_menu_make_selection_on_saved_layer_does_not_collide_with_active_shape_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    // Active shape layer covers x 4..20; saved path literally named "layer" covers x 28..56.
    app.session.execute("shape.create", json!({"kind": "rectangle", "rect": [4, 8, 16, 48]})).unwrap();
    let saved_path = json!({"subpaths": [{"closed": true, "knots": [[28, 8], [56, 8], [56, 56], [28, 56]]}]});
    app.session.execute("path.set", json!({"name": "layer", "saved": true, "path": saved_path})).unwrap();
    app.sync_views();

    apply(&mut app, PathsEvent::command(PathsCommands::MakeSelection, Some(PathRef::Saved(0))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Make Selection dialog is open");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(selection_x_bounds(&app), Some((28, 56)), "used saved path 'layer', not the shape layer's path");
}

/// A saved path called "layer" and the active shape layer's own path (x 4..20), with the panel selecting `selected`.
fn app_with_shape_and_saved_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.session.execute("shape.create", json!({"kind": "rectangle", "rect": [4, 8, 16, 48]})).unwrap();
    let saved_path = json!({"subpaths": [{"closed": true, "knots": [[28, 8], [56, 8], [56, 56], [28, 56]]}]});
    app.session.execute("path.set", json!({"name": "layer", "saved": true, "path": saved_path})).unwrap();
    let work_path = json!({"subpaths": [{"closed": true, "knots": [[4, 8], [20, 8], [20, 56], [4, 56]]}]});
    app.session.execute("path.set", json!({"name": "work", "path": work_path})).unwrap();
    app.sync_views();
    app
}

#[test]
fn row_menu_make_selection_on_an_unselected_saved_layer_row_deselects_the_panel_target() {
    let mut app = app_with_shape_and_saved_layer();
    // The Work Path is the panel's selection; the menu opens on the saved "layer" row.
    app.ui.selected_path = Some("work".into());
    app.ui.selected_path_saved = false;

    apply(&mut app, PathsEvent::command(PathsCommands::MakeSelection, Some(PathRef::Saved(0))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Make Selection dialog is open");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(selection_x_bounds(&app), Some((28, 56)));
    assert_eq!(app.ui.selected_path, None, "a saved path was loaded: nothing is the target path afterwards");
    assert!(!app.ui.selected_path_saved);
    assert!(app.ui.hidden_work_path.is_some(), "the Work Path is hidden, as for any saved path");
}

#[test]
fn row_menu_make_selection_on_the_shape_layer_row_keeps_the_panel_target_with_a_saved_layer_selected() {
    let mut app = app_with_shape_and_saved_layer();
    // The saved "layer" row is the panel's selection; the menu opens on the shape layer's own row.
    app.ui.selected_path = Some("layer".into());
    app.ui.selected_path_saved = true;
    let layer = app.session.active().unwrap().active_layer.unwrap().0;

    apply(&mut app, PathsEvent::command(PathsCommands::MakeSelection, Some(PathRef::Layer(layer))));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Make Selection dialog is open");
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(selection_x_bounds(&app), Some((4, 20)), "used the shape layer's own path");
    assert_eq!(app.ui.selected_path.as_deref(), Some("layer"), "the layer's own path stays the active path");
    assert!(app.ui.selected_path_saved, "the panel's selection was not touched");
}

#[test]
fn row_menu_command_after_make_work_path_resolves_the_work_path_despite_a_stale_saved_flag() {
    let mut app = app_with_shape_and_saved_layer();
    // A saved "layer" was selected, then Make Work Path selected the Work Path without clearing the flag.
    app.ui.selected_path = Some("work".into());
    app.ui.selected_path_saved = true;

    apply(&mut app, PathsEvent::command(PathsCommands::MakeSelection, None));
    testing::show(&mut app);
    let id = open_dialog(&app).expect("Make Selection dialog opens for the Work Path");
    assert_eq!(dialog_text(&app, id, "name").as_deref(), Some("work"));
}
