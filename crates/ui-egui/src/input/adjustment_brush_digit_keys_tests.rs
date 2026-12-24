//! #31673: the number keys set the Adjustment Brush's Opacity, with Shift its Flow, and the next
//! dab paints the mask with them. Through the whole app, with real key events.

use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;

fn app() -> App {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut a = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        a.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
        a.ui.tool = Tool::AdjustmentBrush;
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

/// The mask value in the middle of one click's dab, which makes a new adjustment layer.
fn dab(h: &mut App) -> f32 {
    let app = h.state_mut();
    tool_event(app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    layer.mask.as_ref().expect("the dab made a masked layer").surface.sample_channel(100, 100, 0)
}

#[test]
fn digits_set_opacity_and_shift_digits_set_flow() {
    let mut h = app();
    assert_eq!(values(&h), (100.0, 100.0));
    press(&mut h, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&h), (50.0, 100.0), "5");
    pause(&mut h);
    press(&mut h, Key::Num3, Modifiers::SHIFT);
    assert_eq!(values(&h), (50.0, 30.0), "Shift+3");
    pause(&mut h);
    press(&mut h, Key::Num4, Modifiers::NONE);
    press(&mut h, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&h), (45.0, 30.0), "4 then 5, quickly");
    pause(&mut h);
    press(&mut h, Key::Num0, Modifiers::NONE);
    assert_eq!(values(&h), (100.0, 30.0), "0");
}

#[test]
fn a_dab_after_5_has_half_the_mask_value() {
    let full = dab(&mut app());
    let mut h = app();
    press(&mut h, Key::Num5, Modifiers::NONE);
    let half = dab(&mut h);
    assert!(full > 0.9, "a dab at 100 %: {full}");
    assert!((half / full - 0.5).abs() < 0.05, "{half} is not about half of {full}");
}
