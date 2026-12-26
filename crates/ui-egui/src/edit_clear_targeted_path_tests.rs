//! Edit › Clear with the work path selected in the Paths panel deletes the path and leaves the layer alone (#29600).

use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// A new document with a filled pixel layer over the Background and a work path.
fn fill_new_document(app: &mut PhotocraftApp) {
    for (id, params) in [
        ("file.new", json!({"width": 40, "height": 30})),
        ("layer.new.layer", json!({})),
        ("edit.fill", json!({"contents": "color", "color": [1.0, 0.0, 0.0, 1.0]})),
        ("path.set", json!({"path": {"subpaths": [{"closed": true, "knots": [{"anchor": [5, 5]}, {"anchor": [25, 5]}, {"anchor": [25, 20]}]}]}})),
    ] {
        app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// That document, with the work path selected in the Paths panel.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    fill_new_document(&mut app);
    app.ui.selected_path = Some("work".into());
    app
}

/// Edit › Clear as the menu runs it.
fn clear(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.clear", json!({})).unwrap();
}

/// How opaque the active layer is at the canvas' centre.
fn alpha(app: &PhotocraftApp) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(20, 15)[3]
}

fn has_work_path(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.work_path.is_some()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn clear_deletes_the_selected_work_path_in_one_step_and_keeps_the_layer() {
    let mut app = app();
    let before = steps(&app);
    assert!(crate::menus::is_enabled(&app, "edit.clear"));
    clear(&mut app);
    assert!(!has_work_path(&app));
    assert_eq!(alpha(&app), 1.0, "the layer keeps its pixels");
    assert_eq!(steps(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Delete Selection"));
    app.run("edit.undo", json!({})).unwrap();
    assert!(has_work_path(&app), "Undo brings the path back");
}

#[test]
fn clear_empties_the_pixels_when_the_work_path_is_not_selected() {
    let mut app = app();
    app.ui.selected_path = None;
    clear(&mut app);
    assert!(has_work_path(&app));
    assert_eq!(alpha(&app), 0.0);
}

#[test]
fn clear_with_a_selection_empties_the_selected_pixels() {
    let mut app = app();
    app.run("select.all", json!({})).unwrap();
    app.ui.selected_path = Some("work".into());
    clear(&mut app);
    assert!(has_work_path(&app));
    assert_eq!(alpha(&app), 0.0);
}

#[test]
fn clear_with_a_targeted_mask_clears_the_mask() {
    let mut app = app();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.selected_path = Some("work".into());
    app.ui.mask_target = true;
    clear(&mut app);
    assert!(has_work_path(&app));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Clear Mask"));
}

#[test]
fn clear_with_a_free_transform_box_open_on_the_path_changes_nothing() {
    let mut app = app();
    let path = app.session.active().unwrap().doc.work_path.clone().unwrap();
    crate::transform_tool::begin_path_target(&mut app, json!({"name": "work"}), path).unwrap();
    let before = steps(&app);
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "edit.clear", json!({})).is_err());
    assert!(has_work_path(&app) && app.ui.transform.is_some());
    assert_eq!(alpha(&app), 1.0);
    assert_eq!(steps(&app), before);
}

/// A document switched to before the shell caught up: the other document's selected path is not this one's.
#[test]
fn clear_right_after_a_document_switch_keeps_the_new_documents_path() {
    let mut app = app();
    fill_new_document(&mut app);
    app.session.set_active(0);
    app.sync_views();
    app.ui.selected_path = Some("work".into());
    app.session.set_active(1);
    clear(&mut app);
    assert!(has_work_path(&app));
}
