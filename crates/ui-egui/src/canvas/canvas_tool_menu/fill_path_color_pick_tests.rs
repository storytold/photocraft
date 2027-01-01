//! #29263: while Fill Path is open, a click on the image sets the Foreground colour with the Eyedropper, which shows as the
//! current tool; the dialog stays open, the click adds no History state, and the earlier tool shows again afterwards.

use egui::Modifiers;
use serde_json::json;

use super::pen_dialogs;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::canvas_input::{DialogPick, armed, shown_tool};
use crate::state::Tool;

/// 40 × 20 transparent, one pixel layer: red on the left half, blue on the right; Foreground green; a Work Path; Brush.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20, "background": "transparent"})).unwrap();
    for (x, color) in [(0, "#ff0000"), (20, "#0000ff")] {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 20, "height": 20})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    super::tests::work_path(&mut app);
    app.run("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app
}

fn foreground(app: &PhotocraftApp) -> [f32; 3] {
    let [r, g, b, _] = app.session.tools.foreground;
    [r, g, b]
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5 / 255.0)
}

/// A click at document point `at`; the dialog opens over the canvas, so the view first shows a point it doesn't cover.
fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::clear_of_dialogs(app, at);
    testing::click(app, at, mods);
}

fn cancel(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.cancel::<craft::ui::patterns::form_dialogs::HostedParamDialog>(&ctx));
}

fn open(app: &mut PhotocraftApp) {
    pen_dialogs::open(app, "path.fill", "work");
    testing::frame(app);
}

#[test]
fn fill_path_arms_the_foreground_pick_and_shows_the_eyedropper() {
    let mut app = app();
    assert_eq!(shown_tool(&app), Tool::Brush);
    open(&mut app);
    assert_eq!(armed(&app), Some(DialogPick::FillForeground));
    assert_eq!(shown_tool(&app), Tool::Eyedropper, "toolbar and options bar show the Eyedropper");
    assert_eq!(app.ui.tool, Tool::Brush, "the selected tool itself doesn't change");
    cancel(&mut app);
    assert_eq!(shown_tool(&app), Tool::Brush, "the earlier tool shows again after the dialog closes");
}

#[test]
fn a_click_picks_the_foreground_without_a_history_step_and_the_colour_stays_after_cancel() {
    let mut app = app();
    open(&mut app);
    let (revision, steps) = {
        let st = app.session.active().unwrap();
        (st.revision, st.history.entries().len())
    };
    click(&mut app, [5.5, 10.5], Modifiers::NONE);
    assert!(near(foreground(&app), [1.0, 0.0, 0.0]), "the click picks the red: {:?}", foreground(&app));
    assert!(app.framework.dialogs.get::<craft::ui::patterns::form_dialogs::HostedParamDialog>().is_some(), "the dialog stays open");
    let st = app.session.active().unwrap();
    assert_eq!((st.revision, st.history.entries().len()), (revision, steps), "the click adds no History state");
    cancel(&mut app);
    assert!(near(foreground(&app), [1.0, 0.0, 0.0]), "the colour stays after Cancel: {:?}", foreground(&app));
}

/// Alt-click was not measured, so it keeps today's behaviour: nothing is picked.
#[test]
fn an_alt_click_picks_nothing() {
    let mut app = app();
    open(&mut app);
    click(&mut app, [30.5, 10.5], Modifiers::ALT);
    assert!(near(foreground(&app), [0.0, 1.0, 0.0]), "{:?}", foreground(&app));
    cancel(&mut app);
}

/// Pins unchanged behaviour: Stroke Path is not part of this item and arms no pick.
#[test]
fn stroke_path_arms_no_pick() {
    let mut app = app();
    pen_dialogs::open(&mut app, "path.stroke", "work");
    testing::frame(&mut app);
    assert_eq!(armed(&app), None);
    assert_eq!(shown_tool(&app), Tool::Brush);
    cancel(&mut app);
}
