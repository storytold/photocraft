//! #31976: Escape during an Art History Brush drag ends the stroke there and keeps it as one history state.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{key, move_to, press, release};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// A black fill over the white history source, so restored paint shows white; no Area circle, so strokes start on the
/// pointer's path.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 400, "height": 150, "background": "white"})).unwrap();
    app.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    app.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8.0, "hardness": 1.0, "opacity": 1.0}})).unwrap();
    app.ui.tool = Tool::ArtHistoryBrush;
    app.ui.tool_options.art_history_area = 0.0;
    app.sync_views();
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The columns the white source was restored in.
fn restored(app: &PhotocraftApp) -> Vec<i32> {
    let surface = app.session.active().unwrap().doc.layers[0].surface().unwrap();
    (0..400).filter(|&x| (0..150).any(|y| surface.rgba(x, y)[0] > 0.5)).collect()
}

/// The x of the last point of the committed stroke.
fn committed_end(app: &PhotocraftApp) -> f64 {
    let (_, params) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.artHistoryBrush").unwrap();
    params["points"].as_array().unwrap().last().unwrap()[0].as_f64().unwrap()
}

#[test]
fn escape_mid_drag_keeps_the_stroke_up_to_there_as_one_undoable_state() {
    let mut app = app();
    let before = steps(&app);
    press(&mut app, [40.0, 70.0], NONE);
    move_to(&mut app, [80.0, 70.0], NONE);
    move_to(&mut app, [120.0, 70.0], NONE);
    assert_eq!(steps(&app), before, "nothing is committed while dragging");
    key(&mut app, egui::Key::Escape, NONE);
    assert_eq!(steps(&app), before + 1, "Escape commits the stroke");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Art History Brush"));
    let kept = restored(&app);
    assert!(kept.contains(&80), "the paint along the drag stays: {kept:?}");
    assert!((committed_end(&app) - 120.0).abs() < 1.0, "the stroke ends where Escape was pressed");

    move_to(&mut app, [300.0, 70.0], NONE);
    release(&mut app, [360.0, 70.0], NONE);
    assert_eq!(restored(&app), kept, "the rest of the drag paints nothing");
    assert_eq!(steps(&app), before + 1, "the release adds no state");

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(restored(&app), Vec::<i32>::new(), "one Undo removes the stroke");
}

/// The Brush's Airbrush setting, which the Art History Brush does not have, does not decide for it.
#[test]
fn the_brushs_airbrush_setting_does_not_discard_the_stroke() {
    let mut app = app();
    app.session.tools.brush.build_up = true;
    let before = steps(&app);
    press(&mut app, [40.0, 70.0], NONE);
    move_to(&mut app, [120.0, 70.0], NONE);
    key(&mut app, egui::Key::Escape, NONE);
    release(&mut app, [120.0, 70.0], NONE);
    assert_eq!(steps(&app), before + 1);
}

/// The pen is told by the pointer's kind, as a pen through Windows Ink and the control channel's pointer are.
#[test]
fn escape_keeps_a_pen_stroke_too() {
    use craft::behavior::{PointerButton, PointerSample};
    use craft::ui::runtime::windows::{InjectedPointer, WindowHost};
    let mut app = app();
    let before = steps(&app);
    crate::canvas::testing::shown(&mut app);
    let host = WindowHost::of(&crate::canvas::testing::ctx(&app));
    let at = |app: &PhotocraftApp, x: f64| crate::canvas::testing::to_screen(app, [x, 70.0]);
    let pen = Some(PointerSample::new(0.8));
    let mods = craft::keymap::Mods::NONE;
    let settle = |app: &mut PhotocraftApp| {
        for _ in 0..64 {
            crate::canvas::testing::frame(app);
            if host.injected_idle() {
                return;
            }
        }
        panic!("the injected input was not taken");
    };
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::down(PointerButton::Primary, at(&app, 40.0), mods, pen));
    settle(&mut app);
    for x in [80.0, 120.0] {
        host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::move_to(at(&app, x), mods, pen));
        settle(&mut app);
    }
    assert!(crate::canvas::paint_tool::stroking(&app).is_some_and(|stroke| stroke.pen), "a pen stroke is running");
    key(&mut app, egui::Key::Escape, NONE);
    let kept = restored(&app);
    assert!(kept.contains(&80), "the paint along the drag stays: {kept:?}");
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::up(at(&app, 360.0), mods));
    settle(&mut app);
    assert_eq!(restored(&app), kept, "the release paints nothing");
    assert_eq!(steps(&app), before + 1, "one state for the stroke");
}
