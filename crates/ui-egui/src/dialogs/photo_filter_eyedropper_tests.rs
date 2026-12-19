//! While Image › Adjustments › Photo Filter is open, the Eyedropper is current and a click on the image picks the
//! previewed colour as the Foreground colour (#25862).

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::canvas_input::shown_tool;
use crate::state::Tool;
use craft::ui::dialog::DialogId;

const COMMAND: &str = "image.adjustments.photoFilter";

/// 40 × 20, one pixel layer of (200, 50, 50); Foreground black, the Brush selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#c83232"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app
}

/// Opens Photo Filter with a custom green at 25 % and Preserve Luminosity off.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let params = json!({"color": "#00ff00", "density": 25, "preserveLuminosity": false});
    crate::dialogs::adjust_dialog::open_with_params(app, COMMAND, &params).expect("Photo Filter opens")
}

fn foreground(app: &PhotocraftApp) -> [f32; 3] {
    let [r, g, b, _] = app.session.tools.foreground;
    [r, g, b]
}

fn pixel(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 3] {
    let st = app.session.active().unwrap();
    let [r, g, b, _] = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y);
    [r, g, b]
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.5 / 255.0)
}

fn dialog_color(app: &PhotocraftApp) -> Value {
    crate::dialogs::adjust_dialog::open_params(app).expect("the dialog is open")["color"].clone()
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::clear_of_dialogs(app, at);
    testing::click(app, at, mods);
}

/// The Eyedropper shows as current; a click picks the previewed (filtered) colour, not the stored one, as the
/// Foreground colour. The dialog stays open with its own colour, and nothing is added to the history.
#[test]
fn a_click_picks_the_previewed_colour_as_the_foreground() {
    let mut app = app();
    let before = pixel(&app, 5, 5);
    let id = open(&mut app);
    assert_eq!(shown_tool(&app), Tool::Eyedropper, "the Eyedropper shows as current while Photo Filter is open");
    let revision = app.session.active().unwrap().revision;
    let color = dialog_color(&app);

    click(&mut app, [5.5, 5.5], Modifiers::NONE);
    let picked = foreground(&app);
    assert!(!near(picked, [0.0; 3]), "the click picks a colour: {picked:?}");
    assert!(!near(picked, before), "the pick is the previewed colour, not the stored one: {picked:?} vs {before:?}");
    // The reference's measured pick for this pixel and filter.
    let measured = [183.0, 63.0, 40.0].map(|v: f32| v / 255.0);
    assert!(picked.iter().zip(measured).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0 + 1e-4), "the measured colour: {picked:?}");
    assert_eq!(app.framework.dialogs.stack().top(), Some(id), "the dialog stays open");
    assert_eq!(dialog_color(&app), color, "the filter's own colour is unchanged");
    assert_eq!(app.session.active().unwrap().revision, revision, "the click edits nothing");

    // OK applies the same filter: the picked colour is what the image now holds.
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let applied = pixel(&app, 5, 5);
    assert!(near(picked, applied), "the pick matches the filtered pixel: {picked:?} vs {applied:?}");
    assert_eq!(shown_tool(&app), Tool::Brush, "after OK the Brush shows again");
}

/// Cancel shows the previously selected tool again.
#[test]
fn cancel_shows_the_previous_tool_again() {
    let mut app = app();
    let id = open(&mut app);
    click(&mut app, [30.5, 10.5], Modifiers::NONE);
    assert!(!near(foreground(&app), [0.0; 3]), "the click picks a colour");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(shown_tool(&app), Tool::Brush, "after Cancel the Brush shows again");
}

/// Levels keeps today's behaviour: nothing is armed without one of its own eyedroppers, and the selected tool shows.
#[test]
fn levels_arms_no_pick_of_its_own() {
    let mut app = app();
    let id = crate::dialogs::adjust_dialog::open(&mut app, "image.adjustments.levels").unwrap();
    assert_eq!(crate::dialogs::canvas_input::armed(&app), None, "Levels arms nothing without its eyedroppers");
    assert_eq!(shown_tool(&app), Tool::Brush);
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
}
