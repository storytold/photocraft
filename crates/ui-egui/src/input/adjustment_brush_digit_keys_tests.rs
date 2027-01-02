//! #31673: the number keys set the Adjustment Brush's Opacity, with Shift its Flow, and the next
//! dab paints the mask with them. Key presses injected into the app's keymap, on the canvas alone.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut a = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    a.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
    a.ui.tool = Tool::AdjustmentBrush;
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

/// The mask value in the middle of one click's dab, which makes a new adjustment layer.
fn dab(app: &mut PhotocraftApp) -> f32 {
    testing::click(app, [100.0, 100.0], Modifiers::NONE);
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    layer.mask.as_ref().expect("the dab made a masked layer").surface.sample_channel(100, 100, 0)
}

#[test]
fn digits_set_opacity_and_shift_digits_set_flow() {
    let mut a = app();
    assert_eq!(values(&a), (100.0, 100.0));
    testing::key(&mut a, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&a), (50.0, 100.0), "5");
    pause(&mut a);
    testing::key(&mut a, Key::Num3, Modifiers::SHIFT);
    assert_eq!(values(&a), (50.0, 30.0), "Shift+3");
    pause(&mut a);
    testing::key(&mut a, Key::Num4, Modifiers::NONE);
    testing::key(&mut a, Key::Num5, Modifiers::NONE);
    assert_eq!(values(&a), (45.0, 30.0), "4 then 5, quickly");
    pause(&mut a);
    testing::key(&mut a, Key::Num0, Modifiers::NONE);
    assert_eq!(values(&a), (100.0, 30.0), "0");
}

#[test]
fn a_dab_after_5_has_half_the_mask_value() {
    let mut a = app();
    let layers = a.session.active().unwrap().doc.layers.len();
    let full = dab(&mut a);
    a.session.undo();
    assert_eq!(a.session.active().unwrap().doc.layers.len(), layers, "Undo takes the first dab and its layer back");
    pause(&mut a);
    testing::key(&mut a, Key::Num5, Modifiers::NONE);
    let half = dab(&mut a);
    assert!(full > 0.9, "a dab at 100 %: {full}");
    assert!((half / full - 0.5).abs() < 0.05, "{half} is not about half of {full}");
}
