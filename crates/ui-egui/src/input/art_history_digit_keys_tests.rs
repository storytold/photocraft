//! #31978: the number keys set the Art History Brush's own Opacity, and the next stroke paints
//! with it. Key presses injected into the app's keymap, on the canvas alone.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The Art History Brush over a black fill; its source, the opening state, is white.
fn app() -> Box<PhotocraftApp> {
    let mut a = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    a.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
    a.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    a.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    a.ui.tool = Tool::ArtHistoryBrush;
    testing::shown(&mut a);
    a
}

/// Lets the time in which a second digit joins the first one pass.
fn pause(app: &mut PhotocraftApp) {
    app.canvas_tools.frames.as_mut().expect("the frames ran").advance(1.0);
}

/// The brush's Opacity and Flow in whole percent.
fn values(app: &PhotocraftApp) -> (f32, f32) {
    let b = &app.session.tools.brush;
    ((b.opacity * 100.0).round(), (b.flow * 100.0).round())
}

#[test]
fn digits_set_the_tools_opacity() {
    let mut a = app();
    assert_eq!(values(&a), (100.0, 100.0));
    testing::key(&mut a, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&a), (50.0, 100.0), "5");
    pause(&mut a);
    testing::key(&mut a, Key::Num4, Modifiers::NONE);
    testing::key(&mut a, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&a), (45.0, 100.0), "4 then 5, quickly");
    pause(&mut a);
    testing::key(&mut a, Key::Num0, Modifiers::NONE);
    assert_eq!(values(&a), (100.0, 100.0), "0");
    pause(&mut a);
    testing::key(&mut a, Key::Num3, Modifiers::SHIFT);
    assert_eq!(values(&a), (30.0, 100.0), "Shift+3: the tool has no Flow");
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        pause(&mut a);
        testing::key(&mut a, Key::Num2, Modifiers::NONE);
        pause(&mut a);
        testing::key(&mut a, Key::Num0, modifiers);
        testing::key(&mut a, Key::Num0, modifiers);
        assert_eq!(values(&a), (100.0, 100.0), "0 then 0, quickly, {modifiers:?}");
    }
}

#[test]
fn the_next_stroke_paints_with_the_typed_opacity() {
    let mut a = app();
    testing::key(&mut a, Key::Num5, Modifiers::NONE);
    testing::click(&mut a, [100.0, 100.0], Modifiers::NONE);
    let (_, params) = a.session.journal.iter().rev().find(|(id, _)| id == "paint.artHistoryBrush").expect("a stroke");
    assert_eq!(params["opacity"].as_f64().map(f64::round), Some(50.0));
}
