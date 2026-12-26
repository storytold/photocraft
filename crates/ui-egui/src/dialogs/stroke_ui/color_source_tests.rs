//! #26645: the swatch follows the Foreground, and only a successful OK sets it back.

use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use craft::ui::runtime::memory::set_saved_value;

use super::*;
use crate::smart_filter_dialog::tests::{cancel, confirm, set};

pub(super) fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"contents": "white"})).unwrap();
    app.run("select.rect", json!({"x": 12, "y": 12, "width": 10, "height": 6})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    app
}

pub(super) fn fields(app: &PhotocraftApp, id: DialogId) -> &DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Stroke is open").fields()
}

/// Leave a confirmed choice different from each of the defaults.
pub(super) fn confirm_outside(app: &mut PhotocraftApp) {
    let id = open(app);
    set(app, id, "width", json!(10));
    set(app, id, "location", json!("outside"));
    set(app, id, "mode", json!("multiply"));
    set(app, id, "opacity", json!(40));
    set(app, id, "preserveTransparency", json!(true));
    confirm(app, id);
}

#[test]
fn a_saved_swatch_never_overrides_foreground_and_only_ok_changes_it() {
    let mut app = app();
    let mut saved = DialogFields::new();
    saved.set("color", FieldValue::Color([0.0, 0.0, 1.0]));
    saved.set("width", 4.0);
    set_saved_value(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)), Some(saved));
    let id = open(&mut app);
    assert_eq!(fields(&app, id).number("width"), Some(4.0));
    assert_eq!(fields(&app, id).color("color"), Some([1.0, 0.0, 0.0]));
    set(&mut app, id, "color", json!("#00ff00"));
    cancel(&mut app, id);
    assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0]);

    let id = open(&mut app);
    set(&mut app, id, "color", json!("#00ff00"));
    confirm(&mut app, id);
    assert_eq!(app.session.tools.foreground, [0.0, 1.0, 0.0, 1.0]);
    app.run("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    let id = open(&mut app);
    assert_eq!(fields(&app, id).color("color"), Some([0.0, 0.0, 1.0]));
}

#[test]
fn a_stroke_refused_by_the_pixel_lock_leaves_foreground_alone() {
    let mut app = app();
    let id = open(&mut app);
    set(&mut app, id, "color", json!("#00ff00"));
    app.run("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    let history = app.session.active().unwrap().history.past_len();
    confirm(&mut app, id);
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
    assert_eq!(app.session.tools.foreground, [1.0, 0.0, 0.0, 1.0]);
}
