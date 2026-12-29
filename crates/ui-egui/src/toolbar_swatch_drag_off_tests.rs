//! #27766: a press on a toolbar colour swatch that is let go somewhere else opens that swatch's Color Picker.

use super::*;
use crate::color_picker_ui::PickTarget;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with a document and `tool` in hand.
fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    // The Move tool cannot move a Background layer, so a drag that reached the canvas would not show.
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    app.ui.tool = tool;
    crate::input::shortcut_dispatch::tests::app_harness(app)
}

/// A point on each swatch that the other one does not cover: the front one's top left, the back one's bottom right.
fn swatches(h: &H, verb: &str) -> [Pos2; 2] {
    let rect = |name: &str| -> Rect { h.get_by_role_and_label(Role::RadioButton, &format!("{verb} {name} color")).rect() };
    [rect("foreground").lerp_inside(vec2(0.2, 0.2)), rect("background").lerp_inside(vec2(0.8, 0.8))]
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Press at `from`, move to `to` in steps, release there.
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    for i in 1..=4 {
        h.event(Event::PointerMoved(from.lerp(to, i as f32 / 4.0)));
        h.run_steps(1);
    }
    button(h, to, false);
    h.run_steps(3);
}

fn colors(h: &H) -> [[f32; 4]; 2] {
    [h.state().session.tools.foreground, h.state().session.tools.background]
}

/// Whether each open Color Picker edits the foreground.
fn pickers(h: &H) -> Vec<bool> {
    h.state()
        .color_targets
        .values()
        .map(|target| match target {
            PickTarget::Foreground => true,
            PickTarget::Background => false,
            _ => panic!("a Color Picker for something else"),
        })
        .collect()
}

#[test]
fn a_swatch_press_released_over_the_canvas_opens_its_color_picker() {
    // The Brush would paint and the Move tool would move the layer if the canvas took the drag.
    for (tool, i) in [(Tool::Brush, 0), (Tool::Brush, 1), (Tool::Move, 0), (Tool::Move, 1)] {
        let mut h = harness(tool);
        let from = swatches(&h, "Set")[i];
        let canvas = h.state().last_canvas_rect.center();
        let before = colors(&h);
        let past = h.state().session.active().unwrap().history.past_len();
        drag(&mut h, from, canvas);
        assert_eq!(pickers(&h), [i == 0], "{tool:?}: one Color Picker, for the pressed swatch");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), past, "{tool:?}: the document is not edited");
        assert_eq!(colors(&h), before, "{tool:?}: no colour is dragged");
    }
}

#[test]
fn a_swatch_click_opens_its_color_picker_once() {
    for i in [0, 1] {
        let mut h = harness(Tool::Brush);
        let at = swatches(&h, "Set")[i];
        drag(&mut h, at, at);
        assert_eq!(pickers(&h), [i == 0]);
    }
}

#[test]
fn with_the_eyedropper_a_swatch_press_released_elsewhere_does_nothing() {
    for i in [0, 1] {
        let mut h = harness(Tool::Eyedropper);
        let from = swatches(&h, "Sample the")[i];
        let canvas = h.state().last_canvas_rect.center();
        let before = colors(&h);
        drag(&mut h, from, canvas);
        assert!(pickers(&h).is_empty(), "no Color Picker");
        assert_eq!(colors(&h), before, "and nothing is sampled");
    }
}
