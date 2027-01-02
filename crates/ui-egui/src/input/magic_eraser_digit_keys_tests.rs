//! #11999: Magic Eraser digits set its Opacity; Shift digits set the same field.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = tool;
    app
}

/// Send a current typed digit command at the old fixture's millisecond timestamp.
fn press(app: &mut PhotocraftApp, digit: u8, shift: bool, now_ms: f64) {
    use craft::ui::canvas::OpacityDigit as D;
    let commands = if shift {
        [D::SecondZero, D::SecondOne, D::SecondTwo, D::SecondThree, D::SecondFour, D::SecondFive, D::SecondSix, D::SecondSeven, D::SecondEight, D::SecondNine]
    } else {
        [
            D::OpacityZero,
            D::OpacityOne,
            D::OpacityTwo,
            D::OpacityThree,
            D::OpacityFour,
            D::OpacityFive,
            D::OpacitySix,
            D::OpacitySeven,
            D::OpacityEight,
            D::OpacityNine,
        ]
    };
    let mut fired = crate::blend_keys::test_fired(commands[usize::from(digit)].into());
    fired.time = now_ms / 1000.0;
    crate::opacity_keys::fired(app, &fired);
}

fn layer(app: &PhotocraftApp) -> (f32, f32) {
    let st = app.session.active().unwrap();
    let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
    (l.opacity, l.fill_opacity)
}

#[test]
fn digits_and_shift_digits_set_magic_eraser_opacity() {
    let mut a = app(Tool::MagicEraser);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 100.0);
    press(&mut a, 5, false, 0.0);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 50.0);
    press(&mut a, 0, false, 5000.0);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 100.0);
    press(&mut a, 3, false, 10000.0);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 30.0);
    press(&mut a, 4, false, 20000.0);
    press(&mut a, 5, false, 20300.0);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 45.0);
    let options = serde_json::to_value(&a.ui.tool_options).unwrap();
    assert_eq!(options["magic_eraser_opacity"], json!(45.0));
    press(&mut a, 5, true, 30000.0);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 50.0);
}

#[test]
fn magic_eraser_digits_leave_tolerance_layer_and_brush_alone() {
    let mut a = app(Tool::MagicEraser);
    let tolerance = a.ui.tool_options.magic_eraser_tolerance;
    let layer_before = layer(&a);
    let brush = a.session.tools.brush.clone();
    press(&mut a, 5, false, 0.0);
    assert_eq!(a.ui.tool_options.magic_eraser_tolerance, tolerance);
    assert_eq!(layer(&a), layer_before);
    assert_eq!(a.session.tools.brush, brush);
    press(&mut a, 0, false, 5000.0);
    press(&mut a, 0, false, 5100.0);
    assert_eq!(a.ui.tool_options.magic_eraser_opacity, 100.0, "unmeasured 00 keeps the first zero's value");
}

/// In the app's keymap, plain and Shift digits set the Magic Eraser's opacity, Alt digits don't, and no other option changes.
#[test]
fn keymap_keys_set_magic_eraser_opacity_without_other_changes() {
    use crate::canvas::testing;
    use egui::{Key, Modifiers};
    let mut a = app(Tool::MagicEraser);
    testing::shown(&mut a);
    let before = (a.ui.tool_options.clone(), a.session.tools.brush.clone(), layer(&a));
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
        a.ui.tool_options.magic_eraser_opacity = 17.0;
        let mut expected_options = before.0.clone();
        expected_options.magic_eraser_opacity = if modifiers.alt { 17.0 } else { 50.0 };
        testing::key(&mut a, Key::Num5, modifiers);
        assert_eq!(a.ui.tool_options, expected_options, "{modifiers:?}");
        assert_eq!(a.session.tools.brush, before.1);
        assert_eq!(layer(&a), before.2);
    }
}
