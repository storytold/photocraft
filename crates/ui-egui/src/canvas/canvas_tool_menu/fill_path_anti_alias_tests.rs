//! #29249: Fill Path's Anti-aliased checkbox is greyed and off in Indexed Color and Bitmap documents, and OK there
//! sends `antiAlias: false`. In other modes it is enabled and starts on.

use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use serde_json::{Value, json};

use super::tests::{confirm_hosted, dialog_open, hosted};
use crate::PhotocraftApp;

const ROW: &str = "Anti-aliased";

fn app(mode: ColorMode) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    if mode == ColorMode::Indexed {
        app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    }
    if mode == ColorMode::Bitmap {
        app.run("image.mode.grayscale", json!({})).unwrap();
        app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.mode, mode);
    add_path(&mut app);
    app
}

/// Gives the active document a triangle as its Work Path.
fn add_path(app: &mut PhotocraftApp) {
    let knots = json!([[100, 100], [300, 100], [200, 250]]);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
}

fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

fn dialog(mut app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    super::pen_dialogs::open(&mut app, "path.fill", "work");
    show(app)
}

/// The dialog open in `app`, drawn as the window shows it.
fn show(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    assert!(dialog_open(&app), "Fill Path opened its dialog");
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn enabled(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    !h.get_by_role_and_label(Role::CheckBox, ROW).accesskit_node().is_disabled()
}

fn checked(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    h.get_by_role_and_label(Role::CheckBox, ROW).accesskit_node().toggled() == Some(Toggled::True)
}

/// Presses OK and returns the `antiAlias` that `path.fill` ran with.
fn ok(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Option<bool> {
    h.get_by_label("OK").click();
    h.run_steps(6);
    let (id, params) = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(id, "path.fill");
    params.get("antiAlias").and_then(Value::as_bool)
}

#[test]
fn anti_aliased_is_greyed_and_off_in_indexed_and_bitmap() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        let mut h = dialog(app(mode));
        assert!(!enabled(&h), "{mode:?}");
        assert!(!checked(&h), "{mode:?}");
        h.get_by_role_and_label(Role::CheckBox, ROW).click();
        h.run_steps(3);
        assert!(!checked(&h), "{mode:?}: a click leaves it off");
        assert_eq!(ok(&mut h), Some(false), "{mode:?}");
    }
}

/// A value set from outside the checkbox does not reach the command either.
#[test]
fn a_set_field_cannot_turn_anti_aliasing_on_in_indexed() {
    let mut h = dialog(app(ColorMode::Indexed));
    let dialogs = &mut h.state_mut().framework.dialogs;
    let id = dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some()).unwrap();
    dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field("antiAlias", FieldValue::Bool(true));
    h.run_steps(2);
    assert!(!checked(&h), "the disabled row shows unchecked whatever its field holds");
    assert_eq!(ok(&mut h), Some(false));
}

#[test]
fn anti_aliased_starts_on_in_rgb() {
    let mut h = dialog(app(ColorMode::Rgb));
    assert!(enabled(&h));
    assert!(checked(&h));
    assert_eq!(ok(&mut h), Some(true));
}

#[test]
fn anti_aliased_starts_on_in_the_other_modes_and_depths() {
    for command in ["bits16", "bits32", "cmyk", "lab", "grayscale", "multichannel"] {
        let mut app = app(ColorMode::Rgb);
        app.run(&format!("image.mode.{command}"), json!({})).unwrap();
        let h = dialog(app);
        assert!(enabled(&h), "{command}");
        assert!(checked(&h), "{command}");
    }
}

/// The greyed row of an Indexed Color document leaves nothing behind for the next document.
#[test]
fn anti_aliased_is_on_again_in_an_rgb_document_after_an_indexed_one() {
    let mut h = dialog(app(ColorMode::Indexed));
    assert!(!checked(&h));
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert!(!dialog_open(h.state()), "Cancel closed the dialog");
    let app = h.state_mut();
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    add_path(app);
    super::pen_dialogs::open(app, "path.fill", "work");
    h.run_steps(4);
    assert!(enabled(&h));
    assert!(checked(&h));
}

/// Fill Path remembers its settings (#29250); OK in a greyed dialog keeps the earlier choice, not its `false`.
#[test]
fn ok_in_an_indexed_document_keeps_the_earlier_anti_aliased_choice() {
    for earlier in [None, Some(false)] {
        let mut app = app(ColorMode::Rgb);
        let ctx = app.ctx().clone();
        if let Some(on) = earlier {
            super::pen_dialogs::open(&mut app, "path.fill", "work");
            hosted(&mut app).set_field("antiAlias", FieldValue::Bool(on));
            confirm_hosted(&mut app, &ctx);
        }
        app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
        super::pen_dialogs::open(&mut app, "path.fill", "work");
        confirm_hosted(&mut app, &ctx);
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        add_path(&mut app);
        super::pen_dialogs::open(&mut app, "path.fill", "work");
        assert_eq!(hosted(&mut app).fields().bool("antiAlias"), Some(earlier.unwrap_or(true)), "{earlier:?}");
    }
}

#[test]
fn fill_subpath_follows_the_same_rule() {
    for (mode, on) in [(ColorMode::Indexed, false), (ColorMode::Rgb, true)] {
        let mut app = app(mode);
        super::pen_dialogs::open_subpaths(&mut app, "path.fill", "work", &[0], false);
        let mut h = show(app);
        assert_eq!(enabled(&h), on, "{mode:?}");
        assert_eq!(checked(&h), on, "{mode:?}");
        assert_eq!(ok(&mut h), Some(on), "{mode:?}");
    }
}
