//! #18438: Delete / Backspace with a selection on the Background opens Fill, not Clear.

use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, set_saved_value};
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::delete_key_command;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};

fn app_with_background_selection() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let bg = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    app
}

#[test]
fn delete_on_background_with_a_selection_opens_fill() {
    let app = app_with_background_selection();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), crate::fill_ui::COMMAND);
}

#[test]
fn delete_on_a_normal_layer_keeps_clear() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

/// Indexed Color and Bitmap documents refuse Content-Aware, so Delete there keeps clearing the selection instead of
/// opening a Fill whose OK would fail.
#[test]
fn delete_on_an_indexed_or_bitmap_background_keeps_clear() {
    let mut app = app_with_background_selection();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");

    let mut app = app_with_background_selection();
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    assert_eq!(delete_key_command(&app, "edit.clear".into()), "edit.clear");
}

#[test]
fn edit_clear_id_passthrough_unchanged_for_other_commands() {
    let app = app_with_background_selection();
    assert_eq!(delete_key_command(&app, "layer.delete".into()), "layer.delete");
}

/// The fields of the open Fill dialog.
fn fill_fields(app: &PhotocraftApp) -> DialogFields {
    let dialog = app.framework.dialogs.open_dialogs().into_iter().rev().find(|d| d.key.as_deref() == Some(crate::fill_ui::COMMAND)).expect("Fill is open");
    app.framework.dialogs.get_by_id::<HostedParamDialog>(dialog.id).expect("a parameter dialog").fields().clone()
}

/// An earlier Fill remembered Pattern at 40 % Multiply, under the key the dialog remembers its values by
/// (`dialogs::params::memory_scope`).
fn remember_another_fill(app: &PhotocraftApp) {
    let mut saved = DialogFields::new();
    saved.set("contents", "pattern");
    saved.set("mode", "multiply");
    saved.set("opacity", 40.0);
    saved.set("preserveTransparency", true);
    set_saved_value::<Option<DialogFields>>(app.ctx(), &SaveKey::named(format!("photocraft.{}", crate::fill_ui::COMMAND)), Some(saved));
}

/// The Delete key opens Fill on Content-Aware, Color Adaptation on, Normal, 100 % and Preserve Transparency off, over
/// whatever an earlier Fill remembered.
#[test]
fn delete_opens_fill_on_content_aware_over_remembered_values() {
    let app = app_with_background_selection();
    remember_another_fill(&app);
    let mut h = app_harness(app);
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let f = fill_fields(h.state());
    assert_eq!(f.text("contents"), Some("contentAware"));
    assert_eq!(f.bool("colorAdaptation"), Some(true));
    assert_eq!(f.text("mode"), Some("normal"));
    assert_eq!(f.number("opacity"), Some(100.0));
    assert_eq!(f.bool("preserveTransparency"), Some(false));
}

/// Edit › Fill keeps its own opening: the default Contents on the Background, and the remembered values once there are
/// some.
#[test]
fn edit_fill_on_the_background_keeps_its_opening_values() {
    let mut app = app_with_background_selection();
    crate::fill_ui::open(&mut app);
    assert_eq!(fill_fields(&app).text("contents"), Some("foreground"));

    let mut app = app_with_background_selection();
    remember_another_fill(&app);
    crate::fill_ui::open(&mut app);
    let f = fill_fields(&app);
    assert_eq!((f.text("contents"), f.number("opacity")), (Some("pattern"), Some(40.0)));
}
