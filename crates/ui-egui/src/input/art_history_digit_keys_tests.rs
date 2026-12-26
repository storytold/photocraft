//! #31978: the number keys set the Art History Brush's own Opacity, and the next stroke paints
//! with it. Through the whole app, with real key events.

use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The Art History Brush over a black fill; its source, the opening state, is white.
fn app() -> App {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut a = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        a.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
        a.run("tools.setColors", json!({"foreground": [0.0, 0.0, 0.0, 1.0]})).unwrap();
        a.run("edit.fill", json!({"contents": "foreground"})).unwrap();
        a.ui.tool = Tool::ArtHistoryBrush;
        a
    });
    h.run_steps(4);
    h
}

fn press(h: &mut App, key: Key, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers });
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
}

/// Lets the time in which a second digit joins the first one pass.
fn pause(h: &mut App) {
    h.run_steps(120);
}

/// The brush's Opacity and Flow in whole percent.
fn values(h: &App) -> (f32, f32) {
    let b = &h.state().session.tools.brush;
    ((b.opacity * 100.0).round(), (b.flow * 100.0).round())
}

#[test]
fn digits_set_the_tools_opacity() {
    let mut h = app();
    assert_eq!(values(&h), (100.0, 100.0));
    press(&mut h, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&h), (50.0, 100.0), "5");
    pause(&mut h);
    press(&mut h, Key::Num4, Modifiers::NONE);
    press(&mut h, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&h), (45.0, 100.0), "4 then 5, quickly");
    pause(&mut h);
    press(&mut h, Key::Num0, Modifiers::NONE);
    assert_eq!(values(&h), (100.0, 100.0), "0");
    pause(&mut h);
    press(&mut h, Key::Num3, Modifiers::SHIFT);
    assert_eq!(values(&h), (30.0, 100.0), "Shift+3: the tool has no Flow");
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        pause(&mut h);
        press(&mut h, Key::Num2, Modifiers::NONE);
        pause(&mut h);
        press(&mut h, Key::Num0, modifiers);
        press(&mut h, Key::Num0, modifiers);
        assert_eq!(values(&h), (100.0, 100.0), "0 then 0, quickly, {modifiers:?}");
    }
}

#[test]
fn the_next_stroke_paints_with_the_typed_opacity() {
    let mut h = app();
    press(&mut h, Key::Num5, Modifiers::NONE);
    let app = h.state_mut();
    tool_event(app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    let (_, params) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.artHistoryBrush").expect("a stroke");
    assert_eq!(params["opacity"].as_f64().map(f64::round), Some(50.0));
}
