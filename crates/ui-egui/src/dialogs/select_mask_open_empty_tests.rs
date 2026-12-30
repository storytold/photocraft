//! #31860: Select › Select and Mask (and Ctrl+Alt+R) is enabled with a document open and nothing selected, and opens
//! the workspace with an empty mask; OK with nothing drawn closes it without an error and leaves no selection; a
//! selection drawn there is applied by OK. The command `select.refineEdge` itself keeps refusing a call with no
//! selection, no mask and no edit.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const MENU: &str = "select.selectAndMask";

fn app_with_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 160, "height": 100})).unwrap();
    app.sync_views();
    assert!(app.session.active().unwrap().doc.selection.is_none());
    app
}

fn open_from_menu(app: &mut PhotocraftApp) -> Result<(), String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, MENU, json!({})).map(|_| ())
}

fn ui(app: &mut PhotocraftApp, v: Value) -> Value {
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(app, &ctx, MENU, &v).unwrap()
}

fn frames(app: &mut PhotocraftApp, n: usize) {
    for _ in 0..n {
        crate::canvas::testing::frame(app);
    }
}

#[test]
fn the_menu_entry_is_enabled_with_nothing_selected_and_greyed_without_a_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    assert!(!crate::menus::is_enabled(&app, MENU), "no document: greyed");
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    assert!(app.session.active().unwrap().doc.selection.is_none());
    assert!(crate::menus::is_enabled(&app, MENU), "a document and nothing selected: enabled");
}

/// With no active layer (Select › Deselect Layers) the workspace has nothing to preview and `open` refuses, so the
/// entry stays greyed, as before #31860 (review on #35043).
#[test]
fn the_menu_entry_is_greyed_with_no_active_layer() {
    let mut app = app_with_doc();
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(app.session.active().unwrap().active_layer.is_none());
    assert!(!crate::menus::is_enabled(&app, MENU), "no active layer: greyed");
    assert!(open_from_menu(&mut app).is_err());
    assert!(app.select_mask_target.is_none(), "the workspace stays closed");
}

#[test]
fn the_entry_opens_the_workspace_on_an_empty_mask_with_nothing_selected() {
    let mut app = app_with_doc();
    open_from_menu(&mut app).unwrap();
    assert!(app.select_mask_target.is_some(), "the workspace is open: {:?}", app.ui.status);
    assert!(!app.ui.status_error);
    frames(&mut app, 3);
    assert_eq!(ui(&mut app, json!({}))["selectedProxyPixels"], json!(0), "the mask starts empty");
}

#[test]
fn ok_with_nothing_drawn_closes_without_an_error_and_leaves_no_selection() {
    let mut app = app_with_doc();
    open_from_menu(&mut app).unwrap();
    frames(&mut app, 3);
    let steps = app.session.active().unwrap().history.past_len();
    ui(&mut app, json!({"commit": true}));
    frames(&mut app, 3);
    assert!(!app.dialog_open(), "OK closes the workspace");
    assert!(app.select_mask_target.is_none());
    assert!(!app.ui.status_error, "no error: {:?}", app.ui.status);
    let st = app.session.active().unwrap();
    assert!(st.doc.selection.is_none(), "still no selection");
    assert_eq!(st.history.past_len(), steps, "no history step");
}

#[test]
fn a_selection_drawn_in_the_workspace_is_applied_by_ok() {
    let mut app = app_with_doc();
    open_from_menu(&mut app).unwrap();
    frames(&mut app, 3);
    ui(&mut app, json!({"tool": "brush"}));
    ui(&mut app, json!({"stroke": {"points": [[40.0, 50.0], [90.0, 50.0]]}}));
    frames(&mut app, 3);
    ui(&mut app, json!({"commit": true}));
    frames(&mut app, 3);
    assert!(!app.dialog_open());
    assert!(!app.ui.status_error, "no error: {:?}", app.ui.status);
    assert!(app.session.active().unwrap().doc.selection.is_some(), "the drawn selection is applied");
}

#[test]
fn the_command_still_refuses_a_call_with_no_selection_no_mask_and_no_edit() {
    let mut app = app_with_doc();
    assert!(app.session.execute(crate::select_mask_view::COMMAND, json!({})).is_err());
}
