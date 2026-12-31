//! #29413: emptying Name in Slice Options and pressing OK keeps the slice's stored or automatic name.

use serde_json::json;

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.sync_views();
    app
}

/// The first resolved slice as `slice.list` reports it.
fn first_listed(app: &mut PhotocraftApp) -> Value {
    let listed = app.run("slice.list", json!({})).unwrap();
    listed["slices"][0].clone()
}

/// Opens Slice Options for the first resolved slice, sets every `(field, value)` pair in one dialog, confirms with OK.
fn ok_with_all(app: &mut PhotocraftApp, fields: &[(&str, Value)]) {
    let number = slices::resolve(&app.session.active().unwrap().doc).into_iter().next().unwrap().number;
    app.ui.slices.selected = Some(number);
    let id = open_options(app).unwrap();
    let ctx = app.ctx().clone();
    for (field, value) in fields {
        app.framework.dialogs.set_json_field(&ctx, id, field, value.clone()).unwrap();
    }
    crate::dialogs::testing::confirm(app, id).unwrap();
}

/// Same as [`ok_with_all`] for a single field.
fn ok_with(app: &mut PhotocraftApp, field: &str, value: Value) {
    ok_with_all(app, &[(field, value)]);
}

#[test]
fn emptying_the_name_keeps_a_custom_name() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [10, 10, 50, 40]})).unwrap();
    ok_with(&mut app, "name", json!("my slice/a"));
    assert_eq!(first_listed(&mut app)["name"], "my slice/a", "the typed name is stored");
    ok_with(&mut app, "name", json!(""));
    let listed = first_listed(&mut app);
    assert_eq!(listed["name"], "my slice/a", "an emptied Name keeps the custom name");
    assert_eq!(listed["origin"], "user", "the slice stays a user slice");
}

#[test]
fn emptying_the_name_keeps_an_automatic_name() {
    let mut app = app();
    let before = first_listed(&mut app);
    assert_eq!(before["origin"], "auto", "the document starts with one auto slice");
    ok_with(&mut app, "name", json!(""));
    let after = first_listed(&mut app);
    assert_eq!(after["name"], before["name"], "the slice keeps its automatic name");
}

#[test]
fn emptying_the_name_still_applies_the_other_fields() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [10, 10, 50, 40]})).unwrap();
    ok_with(&mut app, "name", json!("typed"));
    ok_with_all(&mut app, &[("name", json!("")), ("url", json!("u.html"))]);
    let listed = first_listed(&mut app);
    assert_eq!(listed["name"], "typed", "the name is kept");
    assert_eq!(listed["url"], "u.html", "the changed URL is applied");
}

#[test]
fn typing_a_new_name_still_renames_the_slice() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [10, 10, 50, 40]})).unwrap();
    ok_with(&mut app, "name", json!("first"));
    assert_eq!(first_listed(&mut app)["name"], "first");
    ok_with(&mut app, "name", json!("second"));
    assert_eq!(first_listed(&mut app)["name"], "second", "typing a new name still renames");
}
