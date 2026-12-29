//! Dragging an artboard by its name label shows the distance moved beside the pointer (#25458): both axes, as the board
//! snaps, with Smart Guides on or off, until the release. Read from the text the canvas paints.

use egui::epaint::Shape;
use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The issue's document: two boards of one size side by side, their tops at y 50, on a 1000 x 700 canvas shown at
/// 100 %. Snap is on.
fn harness(tool: Tool, smart_guides: bool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "transparent"})).unwrap();
    for x in [50, 550] {
        app.run("layer.new.artboard", json!({"rect": [x, 50, 400, 400], "exactFit": true})).unwrap();
    }
    app.sync_views();
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = smart_guides;
    app.ui.tool = tool;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [500.0, 350.0];
    v.clear_pending();
    h.run_steps(3);
    h
}

/// A point on the second board's name label.
fn on_label(h: &H) -> Pos2 {
    crate::canvas::testing::to_screen(h.state(), [550.0, 50.0]) + vec2(8.0, -10.0)
}

fn press(h: &mut H, at: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn move_to(h: &mut H, at: Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
}

/// Presses the label and moves by each of `path` from there, the button left down.
fn hold_drag(h: &mut H, path: &[[f32; 2]]) -> Pos2 {
    let from = on_label(h);
    move_to(h, from);
    press(h, from, true);
    for by in path {
        move_to(h, from + vec2(by[0], by[1]));
    }
    from
}

fn texts(shape: &Shape, out: &mut Vec<String>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|s| texts(&s.shape, out)),
        Shape::Text(text) => out.push(text.galley.text().to_string()),
        _ => {}
    }
}

/// The arrow and value rows painted in the last pass.
fn readout(h: &H) -> Vec<String> {
    let mut all = Vec::new();
    h.output().shapes.iter().for_each(|clipped| texts(&clipped.shape, &mut all));
    all.retain(|t| ["←", "→", "↑", "↓"].contains(&t.as_str()) || t.ends_with(" px") && t[..t.len() - 3].parse::<i64>().is_ok());
    all
}

fn second_board(h: &H) -> photocraft_geom::Rect {
    h.state().session.active().unwrap().doc.artboards().iter().map(|b| b.2.rect).max_by_key(|r| r.x0).unwrap()
}

/// 37 right and 90 down is off every snap line; the readout keeps showing while the pointer rests and matches where the
/// board lands.
#[test]
fn a_label_drag_shows_the_distance_in_both_axes_until_the_release() {
    let mut h = harness(Tool::Artboard, true);
    let before = second_board(&h);
    let from = hold_drag(&mut h, &[[20.0, 60.0], [37.0, 90.0]]);
    let shown = readout(&h);
    h.run_steps(2);
    assert_eq!(readout(&h), shown, "the readout stays while the pointer rests");
    press(&mut h, from + vec2(37.0, 90.0), false);
    h.run_steps(2);
    let after = second_board(&h);
    let (dx, dy) = (after.x0 - before.x0, after.y0 - before.y0);
    assert!(dx > 0 && dy > 0, "the board moved right and down: {after:?}");
    assert_eq!(shown, ["→".to_string(), format!("{dx} px"), "↓".to_string(), format!("{dy} px")]);
    assert!(readout(&h).is_empty(), "the readout ends with the drag");
}

/// A board pulled 4 px off the other board's top snaps back: 0 px in both axes, with Smart Guides on and off.
#[test]
fn a_board_that_snaps_back_shows_zero_with_smart_guides_on_and_off() {
    for smart_guides in [true, false] {
        let mut h = harness(Tool::Artboard, smart_guides);
        let before = second_board(&h);
        let from = hold_drag(&mut h, &[[0.0, 40.0], [0.0, 4.0]]);
        assert_eq!(readout(&h), ["→", "0 px", "↓", "0 px"], "Smart Guides {smart_guides}");
        press(&mut h, from + vec2(0.0, 4.0), false);
        assert_eq!(second_board(&h), before);
    }
}

/// Left and up turn the arrows, and a drag that starts with the Move tool on the label (#25451) shows the same readout.
#[test]
fn a_label_drag_from_the_move_tool_shows_it_too_with_the_arrows_of_its_direction() {
    let mut h = harness(Tool::Move, true);
    hold_drag(&mut h, &[[-10.0, -10.0], [-23.0, -27.0]]);
    assert_eq!(h.state().ui.tool, Tool::Artboard);
    let shown = readout(&h);
    assert!(matches!(shown.as_slice(), [x, _, y, _] if x == "←" && y == "↑"), "{shown:?}");
}

/// A press that has not moved, and a resize by a handle, move no board: no distance.
#[test]
fn a_press_and_a_resize_show_no_distance() {
    let mut h = harness(Tool::Artboard, true);
    let from = hold_drag(&mut h, &[]);
    assert!(readout(&h).is_empty(), "a press alone");
    press(&mut h, from, false);
    let corner = crate::canvas::testing::to_screen(h.state(), [950.0, 450.0]);
    let before = second_board(&h);
    move_to(&mut h, corner);
    press(&mut h, corner, true);
    move_to(&mut h, corner + vec2(20.0, 60.0));
    move_to(&mut h, corner + vec2(33.0, 77.0));
    assert!(readout(&h).is_empty(), "a resize: {:?}", readout(&h));
    press(&mut h, corner + vec2(33.0, 77.0), false);
    assert_ne!(second_board(&h), before, "the handle was dragged");
}
