//! #29274: OK in Make Selection warns, once the dialog has closed, when nothing is selected ("No pixels are
//! selected.", with "Don't show again") or when no canvas pixel is more than half selected. `path.toSelection` itself
//! opens nothing and reports the faint result as `noPixelsAbove50Percent`.

use craft::ui::dialog::{HostedAlert, StandardPrompt};
use photocraft_color::PixelFormat;
use photocraft_engine::prefs::{RESET_WARNING_DIALOGS, WARNING_DIALOG_KEYS};
use serde_json::{Value, json};

use super::pen_dialogs::MAKE_SELECTION_NO_PIXELS_PREF;
use super::tests::{any_dialog, choose_open, dialog_open, try_confirm_hosted};
use crate::PhotocraftApp;
use crate::state::Tool;

const FAINT: &str = "No pixels are more than 50% selected. The selection edges will not be visible.";

fn subpath(closed: bool, knots: Value) -> Value {
    json!({"closed": closed, "knots": knots})
}

/// The open line along the bottom: a path without area.
fn line() -> Value {
    json!([subpath(false, json!([[20, 280], [380, 280]]))])
}

/// A rectangle fully outside the 400 x 300 canvas.
fn outside() -> Value {
    json!([subpath(true, json!([[500, 100], [600, 100], [600, 200], [500, 200]]))])
}

/// A 0.4 px square inside one pixel.
fn square() -> Value {
    json!([subpath(true, json!([[100.3, 100.3], [100.7, 100.3], [100.7, 100.7], [100.3, 100.7]]))])
}

fn rect() -> Value {
    json!([subpath(true, json!([[100, 100], [300, 100], [300, 200], [100, 200]]))])
}

fn two_rects() -> Value {
    json!([subpath(true, json!([[100, 100], [300, 100], [300, 200], [100, 200]])), subpath(true, json!([[320, 20], [380, 20], [380, 80], [320, 80]]))])
}

/// 400 x 300 at `depth` bits with `subpaths` as its Work Path, the Pen active and nothing selected.
fn app_at(depth: u32, subpaths: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "depth": depth})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": subpaths}})).unwrap();
    app.ui.tool = Tool::Pen;
    app
}

fn app(subpaths: Value) -> Box<PhotocraftApp> {
    app_at(8, subpaths)
}

/// Sets `field` of the open Make Selection dialog.
fn set(app: &mut PhotocraftApp, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    let id = app.framework.dialogs.stack().ids().next().expect("the dialog is open");
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
}

/// Opens Make Selection… from the Pen's menu, sets `fields` and presses OK. OK leaves the path untargeted, so it is
/// targeted first.
fn make_selection(app: &mut PhotocraftApp, fields: &[(&str, Value)]) {
    app.ui.selected_path = Some("work".into());
    choose_open(app, "path.toSelection");
    assert!(dialog_open(app), "Make Selection… opened its dialog");
    for (field, value) in fields {
        set(app, field, value.clone());
    }
    let ctx = app.ctx().clone();
    try_confirm_hosted(app, &ctx).expect("OK is accepted");
    assert!(!dialog_open(app), "OK closed the Make Selection dialog");
}

/// The open "No pixels are selected." warning: a prompt titled Warning.
fn empty_warning(app: &PhotocraftApp) -> bool {
    let Some(prompt) = app.framework.dialogs.get::<StandardPrompt>() else { return false };
    assert_eq!(prompt.shown_title(app.framework.host()), "Warning");
    crate::dialogs::alerts::alerts(app).len() == 1
}

/// The message of the open plain alert (OK only).
fn alert_message(app: &PhotocraftApp) -> Option<String> {
    use craft::ui::dialog::StackDialog as _;
    let alert = app.framework.dialogs.get::<HostedAlert>()?;
    alert.json_fields().and_then(|fields| fields.get("message").and_then(Value::as_str).map(str::to_owned))
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().iter().map(|e| e.to_string()).collect()
}

fn selected(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.selection.is_some()
}

/// The highest selection level on the canvas, of 255.
fn max_level(app: &PhotocraftApp) -> u8 {
    let doc = &app.session.active().unwrap().doc;
    let levels: Vec<f32> = doc.selection.as_ref().expect("a selection").read_region(doc.bounds());
    levels.into_iter().map(|v| (v * 255.0).round() as u8).max().unwrap_or(0)
}

#[test]
fn an_empty_result_warns_after_the_dialog_closed() {
    for (name, path) in [("line", line()), ("outside", outside())] {
        let mut app = app(path);
        let before = steps(&app).len();
        make_selection(&mut app, &[]);
        assert!(empty_warning(&app), "{name}: the Warning is open");
        assert!(alert_message(&app).is_none(), "{name}: no second alert");
        assert!(!selected(&app), "{name}: nothing is selected");
        let after = steps(&app);
        assert_eq!((after.len(), after.last().map(String::as_str)), (before + 1, Some("Selection Change")), "{name}: the step stays");
    }
}

#[test]
fn dont_show_again_silences_the_empty_warning_until_reset_all_warning_dialogs() {
    assert!(WARNING_DIALOG_KEYS.contains(&MAKE_SELECTION_NO_PIXELS_PREF), "Reset All Warning Dialogs knows the key");
    let mut app = app(line());
    make_selection(&mut app, &[]);
    let dialog = crate::dialogs::alerts::alerts(&app)[0];
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog, "skip", json!(true)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, dialog).unwrap();
    assert!(crate::dialogs::alerts::dismissed(&app, MAKE_SELECTION_NO_PIXELS_PREF));
    assert!(!any_dialog(&app));

    make_selection(&mut app, &[]);
    assert!(!any_dialog(&app), "the next empty result shows nothing");
    assert!(!selected(&app));

    app.run(RESET_WARNING_DIALOGS, json!({})).unwrap();
    make_selection(&mut app, &[]);
    assert!(empty_warning(&app), "the reset brings the warning back");
}

#[test]
fn a_faint_result_shows_the_more_than_50_percent_alert_after_close() {
    for (name, path, fields) in [("square", square(), vec![]), ("two rectangles, feather 250", two_rects(), vec![("feather", json!(250))])] {
        let mut app = app(path);
        let before = steps(&app).len();
        make_selection(&mut app, &fields);
        assert_eq!(alert_message(&app).as_deref(), Some(FAINT), "{name}");
        assert!(app.framework.dialogs.get::<StandardPrompt>().is_none(), "{name}: OK only, no Don't show again");
        assert!(selected(&app), "{name}: the selection is kept");
        assert!((1..128).contains(&max_level(&app)), "{name}: faint: {}", max_level(&app));
        let after = steps(&app);
        assert_eq!((after.len(), after.last().map(String::as_str)), (before + 1, Some("Selection Change")), "{name}: the step stays");
    }
}

#[test]
fn a_visible_selection_warns_nothing() {
    let mut plain = app(rect());
    make_selection(&mut plain, &[]);
    assert!(selected(&plain) && !any_dialog(&plain), "a plain rectangle");

    // Subtract is judged by what is left: the path takes a part away and a visible selection stays.
    let mut subtract = app(rect());
    subtract.run("select.rect", json!({"x": 60, "y": 60, "width": 190, "height": 110})).unwrap();
    make_selection(&mut subtract, &[("mode", json!("subtract"))]);
    assert!(selected(&subtract) && !any_dialog(&subtract), "Subtract that leaves a visible selection");

    // The tiny square added to a visible selection: a pixel is still more than half selected.
    let mut add = app(square());
    add.run("select.rect", json!({"x": 200, "y": 60, "width": 50, "height": 50})).unwrap();
    make_selection(&mut add, &[("mode", json!("add"))]);
    assert!(selected(&add) && !any_dialog(&add), "Add to a visible selection");
}

/// Subtract that takes everything away leaves nothing selected, which is what the warning judges.
#[test]
fn subtracting_everything_warns_that_no_pixels_are_selected() {
    let mut app = app(rect());
    app.run("select.rect", json!({"x": 120, "y": 120, "width": 50, "height": 50})).unwrap();
    make_selection(&mut app, &[("mode", json!("subtract"))]);
    assert!(!selected(&app));
    assert!(empty_warning(&app));
}

#[test]
fn the_command_reports_a_faint_selection_in_its_reply() {
    for depth in [8, 16, 32] {
        let mut faint = app_at(depth, square());
        let reply = faint.run("path.toSelection", json!({"name": "work"})).unwrap();
        assert_eq!(reply, json!({"selected": true, "noPixelsAbove50Percent": true}), "{depth}-bit: the square");
        let format = faint.session.active().unwrap().doc.selection.as_ref().unwrap().format();
        assert_eq!(format, PixelFormat::GRAY8, "{depth}-bit: the selection is an 8-bit mask");
        assert!(!any_dialog(&faint), "{depth}-bit: the command opens no dialog");

        let mut feathered = app_at(depth, two_rects());
        let reply = feathered.run("path.toSelection", json!({"name": "work", "feather": 250})).unwrap();
        assert_eq!(reply, json!({"selected": true, "noPixelsAbove50Percent": true}), "{depth}-bit: feather 250");

        let mut plain = app_at(depth, rect());
        let reply = plain.run("path.toSelection", json!({"name": "work"})).unwrap();
        assert_eq!(reply, json!({"selected": true}), "{depth}-bit: a plain rectangle has no extra field");

        for path in [line(), outside()] {
            let mut empty = app_at(depth, path);
            let reply = empty.run("path.toSelection", json!({"name": "work"})).unwrap();
            assert_eq!(reply, json!({"selected": false}), "{depth}-bit: nothing selected");
            assert!(!any_dialog(&empty), "{depth}-bit: the command opens no dialog");
        }
    }
}

/// Not measured, so as before: the shortcuts' commands and the Paths panel's load stay silent.
#[test]
fn the_shortcut_and_the_load_button_stay_silent() {
    for path in [line(), square()] {
        for (command, params) in [
            ("path.toSelection", json!({"name": "work", "remember": false})),
            ("path.addToSelection", json!({"name": "work"})),
            ("path.subtractFromSelection", json!({"name": "work"})),
            ("path.intersectWithSelection", json!({"name": "work"})),
        ] {
            let mut app = app(path.clone());
            let ctx = app.ctx().clone();
            crate::menus::invoke(&mut app, &ctx, command, params).unwrap();
            assert!(!any_dialog(&app), "{command}");
        }
    }
}
