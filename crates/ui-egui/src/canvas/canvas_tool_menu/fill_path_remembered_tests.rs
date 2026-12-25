//! #29250: Fill Path reopens with the settings confirmed last time. Cancel keeps the earlier ones, and the Paths
//! panel's fill button resets them.

use craft::draw::ui::paths::{PathsEvent, PathsFooterButton};
use craft::keymap::Mods;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};

use super::pen_dialogs;
use super::tests::{app, confirm_hosted, hosted, work_path};
use crate::PhotocraftApp;
use crate::direct_select::PathRef;

const RED: [f32; 3] = [1.0, 0.0, 0.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];

/// The colour, opacity, feather and Anti-aliased of an open dialog.
type Settings = (Option<[f32; 3]>, Option<f64>, Option<f64>, Option<bool>);

fn open(app: &mut PhotocraftApp) -> Settings {
    pen_dialogs::open(app, "path.fill", "work");
    let fields = hosted(app).fields();
    (fields.color("color"), fields.number("opacity"), fields.number("feather"), fields.bool("antiAlias"))
}

fn cancel(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel::<HostedParamDialog>(&ctx));
}

fn settings_on_open(app: &mut PhotocraftApp) -> Settings {
    let settings = open(app);
    cancel(app);
    settings
}

fn change(app: &mut PhotocraftApp) {
    let dialog = hosted(app);
    dialog.set_field("opacity", FieldValue::Number(50.0));
    dialog.set_field("feather", FieldValue::Number(12.3));
    dialog.set_field("antiAlias", FieldValue::Bool(false));
}

fn set_foreground(app: &mut PhotocraftApp, [r, g, b]: [f32; 3]) {
    app.session.tools.foreground = [r, g, b, 1.0];
}

#[test]
fn fill_path_remembers_its_settings_until_the_panel_button_resets_them() {
    let mut app = app();
    let ctx = app.ctx().clone();
    work_path(&mut app);
    set_foreground(&mut app, RED);

    open(&mut app);
    change(&mut app);
    confirm_hosted(&mut app, &ctx);
    // Contents was left at Foreground Color, so the colour follows the foreground.
    set_foreground(&mut app, GREEN);
    assert_eq!(settings_on_open(&mut app), (Some(GREEN), Some(50.0), Some(12.3), Some(false)));
    // Another path gets the same settings under its own name.
    pen_dialogs::open(&mut app, "path.fill", "Path 1");
    let fields = hosted(&mut app).fields();
    assert_eq!((fields.text("name"), fields.number("opacity")), (Some("Path 1"), Some(50.0)));
    cancel(&mut app);

    open(&mut app);
    hosted(&mut app).set_field("contents", FieldValue::from("color"));
    hosted(&mut app).set_field("color", FieldValue::Color(BLUE));
    confirm_hosted(&mut app, &ctx);
    assert_eq!(settings_on_open(&mut app), (Some(BLUE), Some(50.0), Some(12.3), Some(false)), "a picked colour is kept");

    open(&mut app);
    assert_eq!(hosted(&mut app).fields().text("contents"), Some("color"), "and so is the choice");
    hosted(&mut app).set_field("opacity", FieldValue::Number(10.0));
    cancel(&mut app);
    assert_eq!(settings_on_open(&mut app), (Some(BLUE), Some(50.0), Some(12.3), Some(false)), "Cancel keeps nothing");

    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::footer(PathsFooterButton::Fill, vec![PathRef::Work], Mods::NONE));
    assert_eq!(settings_on_open(&mut app), (Some(GREEN), Some(100.0), Some(0.0), Some(true)));
}
