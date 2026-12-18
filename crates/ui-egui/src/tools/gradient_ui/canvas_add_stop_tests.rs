//! #17497: a click 8 to 23 px beside a live gradient's line adds a colour stop at the click's projection onto the line,
//! in the foreground colour, selected, as one "New color stop" History state; a click on the line's extension up to
//! 22 px before the start adds one at 0 %; a click on the line itself adds nothing. Measured in the reference
//! application's test document at 100 % zoom: 800 × 600, the line drawn from (100, 300) to (700, 300).

use egui::Modifiers;
use serde_json::{Value, json};

use super::live_overlay::selected_stop;
use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release, window};
use crate::state::Tool;
use craft::color_ui::ui::gradient::StopRef;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// The reference's document at 100 % zoom with its Gradient Fill layer drawn from (100, 300) to (700, 300).
fn reference_document() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    press(&mut app, [100.0, 300.0], Modifiers::NONE);
    release(&mut app, [700.0, 300.0], Modifiers::NONE);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    past_double_click(&mut app);
    (app, layer)
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

/// The colour stops as (location, colour) pairs.
fn stops(app: &mut PhotocraftApp) -> Vec<(f64, String)> {
    let g = get(app);
    g["stops"].as_array().unwrap().iter().map(|s| (s[0].as_f64().unwrap(), s[1].as_str().unwrap_or_default().to_lowercase())).collect()
}

fn states(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

fn past_double_click(app: &mut PhotocraftApp) {
    for _ in 0..60 {
        frame(app);
    }
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    press(app, at, Modifiers::NONE);
    release(app, at, Modifiers::NONE);
    past_double_click(app);
}

#[test]
fn a_click_beside_the_line_adds_a_stop_in_the_foreground_colour_at_its_projection() {
    let (mut app, layer) = reference_document();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let count = states(&app);
    // 15 px above the line at x 253: 25.5 %.
    click(&mut app, [253.0, 285.0]);
    let after = stops(&mut app);
    assert_eq!(after.len(), 3, "the click added a stop: {after:?}");
    let added = after.iter().position(|(t, _)| (t - 0.255).abs() < 1e-4).unwrap_or_else(|| panic!("a stop at 25.5 %: {after:?}"));
    assert_eq!(after[added].1, "#ff0000", "in the foreground colour: {after:?}");
    assert_eq!(selected_stop(&app, layer), Some(StopRef::Color(added)), "the new stop is selected");
    assert_eq!(states(&app), count + 1, "one History state");
    assert_eq!(label(&app).as_deref(), Some("New color stop"));

    // 10 px below the line at x 400: 50 %, black now.
    app.session.tools.foreground = [0.0, 0.0, 0.0, 1.0];
    click(&mut app, [400.0, 310.0]);
    let after = stops(&mut app);
    assert!(after.iter().any(|(t, c)| (t - 0.5).abs() < 1e-4 && c == "#000000"), "a black stop at 50 %: {after:?}");
}

#[test]
fn a_click_on_the_extension_before_the_start_adds_a_stop_at_0_percent() {
    let (mut app, _) = reference_document();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    // 19 px before the start, on the line's extension.
    click(&mut app, [81.0, 300.0]);
    let after = stops(&mut app);
    assert_eq!(after.len(), 3, "the click added a stop: {after:?}");
    assert!(after.iter().any(|(t, c)| *t == 0.0 && c == "#ff0000"), "a red stop at 0 %: {after:?}");
    assert_eq!(label(&app).as_deref(), Some("New color stop"));
}

#[test]
fn a_click_on_the_line_itself_adds_nothing_and_records_nothing() {
    let (mut app, _) = reference_document();
    let (before, count) = (get(&mut app), states(&app));
    click(&mut app, [253.0, 300.0]);
    click(&mut app, [253.0, 306.0]);
    assert_eq!(get(&mut app), before, "the gradient is as it was");
    assert_eq!(states(&app), count, "no History state");
}

#[test]
fn a_click_beside_the_start_adds_nothing() {
    let (mut app, _) = reference_document();
    let (before, count) = (get(&mut app), states(&app));
    // Measured: 18 px below and 5 px right of the start (100, 300).
    click(&mut app, [105.0, 318.0]);
    assert_eq!(get(&mut app), before, "the gradient is as it was");
    assert_eq!(states(&app), count, "no History state");
    // Further along the band the click still adds a stop.
    click(&mut app, [150.0, 318.0]);
    assert_eq!(stops(&mut app).len(), 3, "a stop was added further along");
}

#[test]
fn the_add_band_shows_its_own_cursor() {
    let (mut app, _) = reference_document();
    let cursor = |app: &mut PhotocraftApp, at: [f64; 2]| {
        move_to(app, at, Modifiers::NONE);
        frame(app);
        craft::ui::runtime::cursor::current(app.ctx())
    };
    // Painted, so every system shows the plus (#17504).
    let arrow_plus = Some(craft::behavior::PaintedCursor::badged(craft::behavior::CursorIcon::Default, craft::behavior::CursorBadge::Add).into());
    assert_eq!(cursor(&mut app, [253.0, 285.0]), arrow_plus, "beside the line: the arrow with a plus");
    assert_ne!(cursor(&mut app, [253.0, 300.0]), arrow_plus, "on the line: its own cursor");
    assert_ne!(cursor(&mut app, [253.0, 340.0]), arrow_plus, "past the band: the tool's cursor");
}
