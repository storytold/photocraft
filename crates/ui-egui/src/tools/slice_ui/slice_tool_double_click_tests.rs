//! #29423: a double click on a slice opens Slice Options only with the Slice Select tool.
//!
//! The shared `SliceTool` reports `SliceCommand::Options` on a double click in Slice mode too; `drain`
//! ignores it there, while Slice Select's double click comes from the slice overlay in `canvas_controls`
//! and keeps opening the dialog. A double click with Ctrl (Command on macOS) held was not measured and
//! keeps opening the dialog with the Slice tool.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;
/// The single stored slice: (20, 20) to (220, 170) in document pixels.
const RECT: [i32; 4] = [20, 20, 200, 150];
/// A point inside the stored slice, well away from the canvas edge.
const INSIDE: [f64; 2] = [120.0, 95.0];

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": WIDTH, "height": HEIGHT})).unwrap();
    app.sync_views();
    testing::window(&mut app, egui::vec2(1400.0, 1000.0));
    testing::shown(&mut app);
    app.ui.tool = tool;
    app.ui.extras.snap = false;
    app.sync_views();
    app
}

/// A document with one stored user slice.
fn with_slice(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = app(tool);
    app.run("slice.new", json!({"rect": RECT})).unwrap();
    app.sync_views();
    app
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn stored(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.slices.list.len()
}

fn options_open(app: &PhotocraftApp) -> bool {
    app.ui.slices.options.is_some()
}

#[test]
fn a_double_click_with_the_slice_tool_opens_no_slice_options_and_adds_nothing() {
    let mut app = with_slice(Tool::Slice);
    let (steps, slices) = (history(&app), stored(&app));
    testing::double_click(&mut app, INSIDE, Modifiers::NONE);
    assert!(!options_open(&app), "the Slice tool's double click opens no Slice Options");
    assert_eq!(history(&app), steps, "no history step: {:#?}", app.session.active().unwrap().history.entries());
    assert_eq!(stored(&app), slices, "no slice added");
}

#[test]
fn a_command_double_click_with_the_slice_tool_still_opens_slice_options() {
    // Not measured in the reference application: it keeps today's behaviour.
    let mut app = with_slice(Tool::Slice);
    let (steps, slices) = (history(&app), stored(&app));
    testing::double_click(&mut app, INSIDE, Modifiers::COMMAND);
    assert!(options_open(&app), "a Ctrl/Command double click with the Slice tool keeps opening Slice Options");
    assert_eq!(history(&app), steps, "opening the dialog adds no history step");
    assert_eq!(stored(&app), slices, "opening the dialog adds no slice");
}

#[test]
fn a_double_click_with_slice_select_opens_slice_options_for_the_clicked_slice() {
    let mut app = with_slice(Tool::SliceSelect);
    let (steps, slices) = (history(&app), stored(&app));
    testing::double_click(&mut app, INSIDE, Modifiers::NONE);
    assert!(options_open(&app), "Slice Select's double click opens Slice Options");
    assert_eq!(history(&app), steps, "opening the dialog adds no history step");
    assert_eq!(stored(&app), slices, "opening the dialog adds no slice");
}

#[test]
fn slice_select_still_opens_slice_options_on_an_auto_slice() {
    // A document with no stored slice is one auto slice over the whole canvas.
    let mut app = app(Tool::SliceSelect);
    assert!(app.session.active().unwrap().doc.slices.list.is_empty(), "no stored slice");
    let steps = history(&app);
    testing::double_click(&mut app, [f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0], Modifiers::NONE);
    assert!(options_open(&app), "Slice Select's double click opens Slice Options for the auto slice");
    assert_eq!(history(&app), steps, "opening the dialog adds no history step");
}
