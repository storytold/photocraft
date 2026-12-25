use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn stored(app: &PhotocraftApp) -> Vec<photocraft_doc::slices::Slice> {
    app.session.active().unwrap().doc.slices.list.clone()
}

/// Opens Slice Options on slice `number` and presses OK untouched: nothing may change.
fn assert_untouched_ok_is_no_edit(app: &mut PhotocraftApp, number: usize) {
    app.ui.slices.selected = Some(number);
    let (steps, slices) = (history(app), stored(app));
    let id = open_options(app).unwrap();
    crate::dialogs::testing::confirm(app, id).unwrap();
    assert_eq!(history(app), steps);
    assert_eq!(stored(app), slices);
    assert_eq!(app.ui.slices.selected, Some(number));
    assert_eq!(app.ui.slices.options, None);
}

/// #29408: an auto slice stays an auto slice.
#[test]
fn untouched_ok_leaves_an_auto_slice_alone() {
    let mut app = app();
    assert_untouched_ok_is_no_edit(&mut app, 1);
    assert!(stored(&app).is_empty());
}

#[test]
fn untouched_ok_leaves_a_user_slice_alone() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 40, 30]})).unwrap();
    assert_untouched_ok_is_no_edit(&mut app, 1);
}

#[test]
fn untouched_ok_leaves_a_layer_based_slice_alone() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.newLayerBasedSlice", json!({})).unwrap();
    assert_untouched_ok_is_no_edit(&mut app, 1);
}

#[test]
fn changed_ok_still_promotes_an_auto_slice_in_one_step() {
    let mut app = app();
    app.ui.slices.selected = Some(1);
    let auto = resolved(&app, 1).unwrap();
    let steps = history(&app);
    let id = open_options(&mut app).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "url", json!("u.html")).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app), steps + 1);
    let slices = stored(&app);
    assert_eq!(slices.len(), 1);
    assert_eq!((slices[0].origin, slices[0].rect, &slices[0].name), (SliceOrigin::User, auto.rect, &auto.name));
    assert_eq!(slices[0].url, "u.html");
}
