//! #25350: applying a box that distorts one live shape first asks whether to turn it into a regular path. Yes applies
//! it, No cancels the whole transform. The document is the measured one: a live rectangle 300,450 to 500,650 whose
//! bottom-right corner is dragged to (450,600).

use craft::behavior::geometry::quad::BoxState;
use craft::behavior::kurbo::{Point, Vec2};
use craft::ui::dialog::DialogId;
use egui::Key;
use egui_kittest::kittest::Queryable as _;
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::dialogs::live_shape_prompt::{LiveShapeAsk, PREF};
use crate::layers_panel_nodes::{H, harness};

const QUESTION: &str = "This operation will turn a live shape into a regular path. Continue?";

/// The window with the live rectangle active over a pixel layer, and both layers' ids.
fn window() -> (H, u64, u64) {
    let mut s = Session::new();
    s.edit_prefs(|p| p.general.auto_show_home_screen = false);
    s.execute("file.new", json!({"width": 1000, "height": 800})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let pixels = s.active().unwrap().active_layer.unwrap().0;
    let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [300, 450, 200, 200], "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    let mut h = harness(s);
    h.state_mut().ui.tool = crate::state::Tool::Move;
    h.run_steps(4);
    (h, shape, pixels)
}

fn open(h: &mut H, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "{command} opens a box");
}

/// Moves the box's corners from where they are, in the order top left, top right, bottom right, bottom left.
fn move_corners(h: &mut H, by: [[f64; 2]; 4]) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        let mut quad: [Point; 4] = b.quad;
        for (corner, [x, y]) in quad.iter_mut().zip(by) {
            *corner += Vec2::new(x, y);
        }
        *b = BoxState::new(quad, b.pivot);
    });
    h.run_steps(2);
}

/// The measured drag: the bottom-right corner alone, from (500,650) to (450,600).
fn distort(h: &mut H) {
    move_corners(h, [[0.0; 2], [0.0; 2], [-50.0, -50.0], [0.0; 2]]);
}

fn enter(h: &mut H) {
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<LiveShapeAsk>(app)
}

fn info(h: &mut H, shape: u64) -> Value {
    h.state_mut().run("shape.info", json!({"layer": shape})).unwrap()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

#[test]
fn enter_on_a_distorted_live_shape_asks_and_yes_applies_it_in_one_step() {
    let (mut h, shape, _) = window();
    let (before, n) = (info(&mut h, shape), steps(&h));
    open(&mut h, "edit.transform.distort");
    distort(&mut h);
    enter(&mut h);
    assert!(question(h.state()).is_some(), "Enter asks, and does not answer its own question");
    assert!(h.query_by_label_contains(QUESTION).is_some());
    assert!(h.state().ui.transform.is_some(), "the box waits for the answer");
    assert_eq!((info(&mut h, shape), steps(&h)), (before, n), "nothing changes before the answer");

    enter(&mut h);
    assert!(question(h.state()).is_none(), "Yes is the default button");
    assert!(h.state().ui.transform.is_none());
    let after = info(&mut h, shape);
    assert_eq!((&after["kind"], &after["live"]), (&json!("path"), &Value::Null));
    let corner = &after["path"]["subpaths"][0]["knots"][2]["anchor"];
    let (x, y) = (corner[0].as_f64().unwrap(), corner[1].as_f64().unwrap());
    assert!((x - 450.0).abs() < 1e-3 && (y - 600.0).abs() < 1e-3, "the corner landed at {x},{y}");
    assert_eq!(steps(&h), n + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Free Transform"));
}

#[test]
fn no_and_escape_cancel_the_whole_transform() {
    for escape in [false, true] {
        let (mut h, shape, _) = window();
        let (before, n) = (info(&mut h, shape), steps(&h));
        open(&mut h, "edit.transform.perspective");
        distort(&mut h);
        enter(&mut h);
        assert!(question(h.state()).is_some());
        if escape {
            h.key_press(Key::Escape);
            h.run_steps(4);
        } else {
            click(&mut h, "No");
        }
        assert!(question(h.state()).is_none());
        assert!(h.state().ui.transform.is_none(), "the box is gone, escape {escape}");
        assert_eq!((info(&mut h, shape), steps(&h)), (before, n), "the shape is as it was, escape {escape}");
    }
}

/// A corner on the line between its neighbours: no transform maps the shape there, so Yes could only fail. The last
/// box is that far off the line which the commit rounds away.
#[test]
fn a_box_that_cannot_be_applied_does_not_ask() {
    let to_centre = [[100.0, 100.0], [-100.0, 100.0], [-100.0, -100.0], [100.0, -100.0]];
    let mut boxes: Vec<[[f64; 2]; 4]> = (0..4).map(|corner| std::array::from_fn(|i| if i == corner { to_centre[i] } else { [0.0; 2] })).collect();
    boxes.push([[0.0; 2], [0.0; 2], [-100.0 + 4e-10, -100.0], [0.0; 2]]);

    let (mut h, shape, _) = window();
    let (before, n) = (info(&mut h, shape), steps(&h));
    let mut asked = Vec::new();
    for by in boxes {
        open(&mut h, "edit.transform.distort");
        move_corners(&mut h, by);
        enter(&mut h);
        if question(h.state()).is_some() {
            asked.push(by);
            click(&mut h, "No");
            continue;
        }
        assert!(h.state().ui.transform.is_some() && h.state().ui.status_error, "the box stays, with the reason in the status bar: {by:?}");
        assert_eq!((info(&mut h, shape), steps(&h)), (before.clone(), n));
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(2);
    }
    assert!(asked.is_empty(), "asked for {asked:?}");
}

/// The other ways to apply a box: the options bar's or the task bar's button, and a click on the pasteboard.
#[test]
fn the_done_button_and_a_click_on_the_pasteboard_ask_too() {
    let (mut h, _, _) = window();
    open(&mut h, "edit.freeTransform");
    distort(&mut h);
    click(&mut h, "Done");
    assert!(question(h.state()).is_some(), "Done asks");
    click(&mut h, "No");

    open(&mut h, "edit.freeTransform");
    distort(&mut h);
    crate::transform_tool::apply_click(h.state_mut(), Point::new(-20.0, -20.0), false);
    assert!(question(h.state()).is_some(), "a click that applies the box asks");
}

#[test]
fn dont_show_again_is_kept_on_yes_and_shared_with_the_path_tools() {
    let (mut h, shape, _) = window();
    open(&mut h, "edit.transform.distort");
    distort(&mut h);
    enter(&mut h);
    let id = question(h.state()).expect("the question");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    click(&mut h, "Yes");
    assert_eq!(info(&mut h, shape)["live"], Value::Null);
    assert!(alerts::dismissed(h.state(), PREF), "the preference Delete Anchor Point reads");

    let other = h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [600, 100, 200, 200], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(2);
    open(&mut h, "edit.transform.distort");
    distort(&mut h);
    enter(&mut h);
    assert!(question(h.state()).is_none(), "the question does not come back");
    assert_eq!(info(&mut h, other)["live"], Value::Null, "and the distort is applied");
}

/// Half a pixel on a large shape is a distort too: the engine makes it a path, so it asks.
#[test]
fn a_small_corner_drag_of_a_large_live_shape_asks() {
    let (mut h, _, _) = window();
    let large = h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [20, 20, 900, 700], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(2);
    open(&mut h, "edit.transform.distort");
    move_corners(&mut h, [[0.0; 2], [0.0; 2], [-0.5, -0.5], [0.0; 2]]);
    enter(&mut h);
    assert!(question(h.state()).is_some());
    click(&mut h, "Yes");
    assert_eq!(info(&mut h, large)["live"], Value::Null, "what the question warned about");
}

#[test]
fn moves_scales_rotations_and_skews_of_a_live_shape_do_not_ask() {
    let (sin, cos) = 0.5_f64.sin_cos();
    let turned = [[-100.0, -100.0], [100.0, -100.0], [100.0, 100.0], [-100.0, 100.0]].map(|[x, y]| [x * cos - y * sin - x, x * sin + y * cos - y]);
    let cases = [
        ("turn", turned),
        ("move", [[30.0, 20.0]; 4]),
        ("scale", [[0.0, 0.0], [50.0, 0.0], [50.0, 70.0], [0.0, 70.0]]),
        // A quarter turn clockwise about the centre: each corner goes to the next one's place.
        ("rotate", [[200.0, 0.0], [0.0, 200.0], [-200.0, 0.0], [0.0, -200.0]]),
        ("skew", [[40.0, 0.0], [40.0, 0.0], [0.0, 0.0], [0.0, 0.0]]),
    ];
    for (name, by) in cases {
        let (mut h, _, _) = window();
        let n = steps(&h);
        open(&mut h, "edit.freeTransform");
        move_corners(&mut h, by);
        enter(&mut h);
        assert!(question(h.state()).is_none(), "{name} does not ask");
        assert!(h.state().ui.transform.is_none(), "{name} is applied");
        assert_eq!(steps(&h), n + 1, "{name} is one step");
    }
}

#[test]
fn several_layers_a_plain_path_and_pixels_are_distorted_without_asking() {
    let (mut h, shape, pixels) = window();
    h.state_mut().run("layer.select", json!({"layers": [pixels, shape]})).unwrap();
    h.run_steps(2);
    open(&mut h, "edit.transform.distort");
    assert!(h.state().ui.transform.as_ref().unwrap().layers.len() > 1, "one box over both layers");
    distort(&mut h);
    enter(&mut h);
    assert!(question(h.state()).is_none(), "several layers never ask");
    assert_eq!(info(&mut h, shape)["live"], Value::Null, "though the shape becomes a path");

    for layer in [shape, pixels] {
        h.state_mut().run("layer.select", json!({"layer": layer})).unwrap();
        h.run_steps(2);
        let n = steps(&h);
        open(&mut h, "edit.transform.distort");
        distort(&mut h);
        enter(&mut h);
        assert!(question(h.state()).is_none(), "only a live shape asks");
        assert_eq!(steps(&h), n + 1);
    }
}

/// Not measured, so as before: picking another tool applies the box at once and never leaves a question behind.
#[test]
fn picking_another_tool_applies_the_distort_without_asking() {
    let (mut h, shape, _) = window();
    open(&mut h, "edit.transform.distort");
    distort(&mut h);
    h.state_mut().ui.tool = crate::state::Tool::Brush;
    h.run_steps(4);
    assert!(question(h.state()).is_none() && h.state().ui.transform.is_none());
    assert_eq!(info(&mut h, shape)["live"], Value::Null);
}

/// A script can switch documents and answer Yes before the next frame, and switch back: the box is applied in its own
/// document, and a ticked "Don't show again" is kept.
#[test]
fn yes_after_a_document_switch_still_applies_the_box() {
    for back in [false, true] {
        let (mut h, shape, _) = window();
        let n = steps(&h);
        let activate = |h: &mut H, index: usize| h.state_mut().run("document.activate", json!({"document": index})).unwrap();
        h.state_mut().run("file.new", json!({"width": 100, "height": 100})).unwrap();
        activate(&mut h, 0);
        h.run_steps(4);
        open(&mut h, "edit.transform.distort");
        distort(&mut h);
        enter(&mut h);
        let id = question(h.state()).expect("the question");
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();

        activate(&mut h, 1);
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        assert_eq!(h.state().session.active_index(), Some(1), "the switch stays");
        if back {
            activate(&mut h, 0);
        }
        h.run_steps(4);
        assert!(question(h.state()).is_none() && h.state().ui.transform.is_none(), "switched back {back}");
        assert!(alerts::dismissed(h.state(), PREF), "switched back {back}");
        activate(&mut h, 0);
        assert_eq!(info(&mut h, shape)["live"], Value::Null, "Yes isn't lost, switched back {back}");
        assert_eq!(steps(&h), n + 1);
    }
}

/// A script can end the box while its question is open: the question goes with it.
#[test]
fn the_question_closes_when_its_box_ends_another_way() {
    let (mut h, shape, _) = window();
    let n = steps(&h);
    open(&mut h, "edit.transform.distort");
    distort(&mut h);
    enter(&mut h);
    assert!(question(h.state()).is_some());
    h.state_mut().ui.tool = crate::state::Tool::Brush;
    h.run_steps(4);
    assert!(question(h.state()).is_none(), "nothing is left to answer");
    assert_eq!(info(&mut h, shape)["live"], Value::Null, "the tool switch applied the box");
    assert_eq!(steps(&h), n + 1);
}
