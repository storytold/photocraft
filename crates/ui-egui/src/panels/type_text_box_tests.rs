//! #31504: for one line of upright point type the Transform fields of Properties show its text box, from the origin to
//! the end of the last letter's advance and as high as the line, not the painted letters.

use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const ORIGIN: [f64; 2] = [100.0, 150.0];

/// Properties over a type layer made with `params` on top of a 48 pt text at [`ORIGIN`].
fn harness(params: Value) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let mut all = json!({"x": ORIGIN[0], "y": ORIGIN[1], "text": "Hello World", "size": 48});
    all.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    app.run("type.create", all).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn line(text: &str) -> H {
    let mut h = harness(json!({"text": text}));
    settle(&mut h);
    h
}

/// Runs passes until the fields show the active layer's measured text box, and returns it, `[x0, y0, x1, y1]`. Another
/// test can hold the shared text engine, which leaves the fields on the letters' bounds for a while.
fn settle(h: &mut H) -> [f64; 4] {
    let start = Instant::now();
    loop {
        h.run_steps(1);
        let st = h.state().session.active().unwrap();
        if let Some(bb @ [x0, y0, x1, y1]) = super::point_type_box(h.state(), st.doc.layer(st.active_layer.unwrap()).unwrap())
            && values(h).iter().zip([x0, y0, x1 - x0, y1 - y0]).all(|(a, b)| (a - b).abs() < 0.01)
        {
            return bb;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the fields show {:?}, not a measured text box", values(h));
        std::thread::yield_now();
    }
}

/// The Transform fields: X, Y, W, H.
fn values(h: &H) -> [f64; 4] {
    ["X position", "Y position", "Width", "Height"]
        .map(|label| h.query_all_by_role_and_label(Role::SpinButton, label).next().expect(label).accesskit_node().numeric_value().expect(label))
}

/// The painted letters: x, y, width, height.
fn ink(h: &H) -> [f64; 4] {
    let st = h.state().session.active().unwrap();
    let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
    [b.x0, b.y0, b.width() as i32, b.height() as i32].map(f64::from)
}

fn near(a: &[f64], b: &[f64]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.0)
}

/// Types `text` into the Transform field `label` and presses Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    let field = |h: &H| h.query_all_by_role_and_label(Role::SpinButton, label).next().expect("the field").rect().center();
    let at = field(h);
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn the_fields_show_the_text_box_not_the_letters() {
    let h = line("Hello World");
    let ([x, y, w, hh], [ix, iy, iw, ih]) = (values(&h), ink(&h));
    assert!((x - ORIGIN[0]).abs() <= 1.0, "X is the origin: {x}");
    assert!(x < ix && x + w > ix + iw, "from the origin to the last advance: {x} + {w} around {ix} + {iw}");
    assert!(y < iy && y + hh > iy + ih, "the whole line's height: {y} + {hh} around {iy} + {ih}");
    // W is a sum of advances, so twice the text is twice as wide, which the letters' own width is not.
    let (one, two) = (values(&line("nn")), values(&line("nnnn")));
    assert!((two[2] - 2.0 * one[2]).abs() <= 1.0, "{two:?} twice {one:?}");
}

#[test]
fn letters_with_the_same_advances_leave_the_fields() {
    let (a, b) = (line("non"), line("onn"));
    assert_ne!(ink(&a), ink(&b), "the painted letters differ");
    // The letters' own bounds are whole pixels, so they differ by more than this.
    let (a, b) = (values(&a), values(&b));
    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 0.1), "{a:?} and {b:?}");
}

#[test]
fn a_typed_size_keeps_the_left_and_top_edges() {
    let mut h = line("Hello World");
    h.state_mut().ui.properties_linked = false;
    h.run_steps(2);
    let [x, y, w, hh] = values(&h);
    let double = (w * 2.0).round();
    type_into(&mut h, "Width", &double.to_string());
    settle(&mut h);
    assert!(near(&values(&h), &[x, y, double, hh]), "{:?} from {:?}", values(&h), [x, y, w, hh]);
    let taller = (hh * 1.5).round();
    type_into(&mut h, "Height", &taller.to_string());
    settle(&mut h);
    assert!(near(&values(&h), &[x, y, double, taller]), "{:?}", values(&h));
}

#[test]
fn a_change_of_part_of_a_pixel_applies() {
    let mut h = line("Hello World");
    let before = values(&h)[2];
    let typed = ((before + 0.3) * 10.0).round() / 10.0;
    type_into(&mut h, "Width", &typed.to_string());
    settle(&mut h);
    assert!((values(&h)[2] - typed).abs() < 0.05, "{} from {before}, typed {typed}", values(&h)[2]);
}

#[test]
fn the_fields_print_the_box_s_fractions() {
    let mut h = harness(json!({"x": 100.5}));
    settle(&mut h);
    for (label, value) in ["X position", "Y position", "Width", "Height"].into_iter().zip(values(&h)) {
        let text = h.query_all_by_role_and_label(Role::SpinButton, label).next().expect(label).accesskit_node().value().expect(label);
        let printed: f64 = text.split_whitespace().next().expect(label).parse().expect(label);
        assert!((printed - value).abs() <= 0.006, "{label} prints {text} for {value}");
    }
}

#[test]
fn a_typed_position_is_reached_from_a_fraction_of_a_pixel() {
    let mut h = harness(json!({"x": 100.5}));
    settle(&mut h);
    type_into(&mut h, "X position", "111");
    settle(&mut h);
    assert!((values(&h)[0] - 111.0).abs() < 0.001, "{:?}", values(&h));
    type_into(&mut h, "Y position", "90");
    settle(&mut h);
    assert!((values(&h)[0] - 111.0).abs() < 0.001 && (values(&h)[1] - 90.0).abs() < 0.001, "{:?}", values(&h));
}

/// A typed X on point text is a "Move" step whether the move has a fraction (`edit.transform`) or is whole
/// (`layer.translate`).
#[test]
fn a_typed_position_is_a_move_step_with_or_without_a_fraction() {
    let mut h = harness(json!({"x": 100.5}));
    settle(&mut h);
    let last = |h: &H| h.state().session.active().unwrap().history.entries().last().cloned();
    type_into(&mut h, "X position", "111");
    settle(&mut h);
    assert_eq!(last(&h).as_deref(), Some("Move"), "a move by 10.5 px");
    type_into(&mut h, "X position", "112");
    settle(&mut h);
    assert_eq!(last(&h).as_deref(), Some("Move"), "a move by 1 px");
}

/// A W scrub begun while the engine is busy edits the letters' width, also when it ends with the text box back. Stretched
/// ten times, the box is wider than the letters by more than the scrub adds, so mixing the two would shrink the layer.
#[test]
fn a_scrub_keeps_the_kind_of_box_it_began_on() {
    let mut h = line("Hi");
    h.state_mut().run("type.edit", json!({"transform": [10, 0, 0, 1, ORIGIN[0], ORIGIN[1]]})).unwrap();
    h.state_mut().ui.properties_linked = false;
    let [x0, _, x1, _] = settle(&mut h);
    let [_, _, letters, _] = ink(&h);
    let (ready, locked) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let render = std::thread::spawn(move || {
        let _guard = photocraft_text::shared().lock().unwrap();
        ready.send(()).unwrap();
        // Bound a deadlock if the panel starts waiting on the engine.
        wait.recv_timeout(Duration::from_secs(5))
    });
    locked.recv().unwrap();
    h.ctx.data_mut(|data| data.remove_temp::<super::PointBox>(egui::Id::unique("pc-properties-point-type-box")));
    h.run_steps(4);
    assert!((values(&h)[2] - letters).abs() < 0.5, "busy, the letters' width: {} for {letters}", values(&h)[2]);
    // The W caption left of the field is what scrubs it.
    let field = h.query_all_by_role_and_label(Role::SpinButton, "Width").next().expect("the field").rect();
    let from = egui::pos2(field.left() - 10.0, field.center().y);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(from));
    h.event(button(from, true));
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(from + vec2(8.0, 0.0)));
    h.run_steps(2);
    let _ = release.send(());
    assert!(render.join().unwrap().is_ok(), "the panel waited on the engine");
    let start = Instant::now();
    loop {
        h.run_steps(1);
        let st = h.state().session.active().unwrap();
        if super::point_type_box(h.state(), st.doc.layer(st.active_layer.unwrap()).unwrap()).is_some() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no measured text box");
        std::thread::yield_now();
    }
    let to = from + vec2(20.0, 0.0);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    h.event(button(to, false));
    h.run_steps(2);
    let [left, _, right, _] = settle(&mut h);
    assert!(ink(&h)[2] > letters, "the scrub widened the letters: {} from {letters}", ink(&h)[2]);
    assert!(right - left > x1 - x0, "and so the box: {} from {}", right - left, x1 - x0);
}

/// A linked H on a box under a pixel wide keeps the typed height, and the width follows it.
#[test]
fn a_linked_height_on_narrow_text_keeps_the_proportions() {
    let mut h = line("l");
    let [x0, y0, x1, _] = settle(&mut h);
    h.state_mut().run("type.edit", json!({"transform": [0.4 / (x1 - x0), 0, 0, 1, x0, ORIGIN[1]]})).unwrap();
    h.state_mut().ui.properties_linked = true;
    settle(&mut h);
    let [_, y, w, hh] = values(&h);
    assert!(w < 1.0 && (y - y0).abs() < 0.01, "a narrow box: {w} at {y}");
    let taller = (hh * 1.5).round();
    type_into(&mut h, "Height", &taller.to_string());
    settle(&mut h);
    let [_, _, new_w, new_h] = values(&h);
    assert!((new_h - taller).abs() < 0.01, "{new_h} for {taller}");
    assert!((new_w / new_h - w / hh).abs() < 1e-4, "{new_w} x {new_h} from {w} x {hh}");
}

/// The corners of so wide a box at a fraction of a pixel don't add up exactly; the text must stay upright all the same.
#[test]
fn a_very_wide_size_leaves_the_text_box() {
    let mut h = line("Hello World");
    // `type.create` reads `f32`; only an `f64` origin such as this one leaves the corners a rounding error apart.
    h.state_mut().run("type.edit", json!({"transform": [1, 0, 0, 1, 100.1, ORIGIN[1]]})).unwrap();
    h.state_mut().ui.properties_linked = false;
    settle(&mut h);
    type_into(&mut h, "Width", "20000");
    settle(&mut h);
    assert!((values(&h)[2] - 20000.0).abs() < 0.05, "{:?}", values(&h));
}

/// With several layers selected the fields show their joint box of painted pixels, and a typed size scales the active
/// layer's letters by as much as before.
#[test]
fn a_size_typed_with_several_layers_selected_scales_from_the_letters() {
    let mut h = line("Hello World");
    let text = h.state().session.active().unwrap().active_layer.unwrap().0;
    // A copy in the same place, so the joint box is that of one layer's letters.
    h.state_mut().run("type.create", json!({"x": ORIGIN[0], "y": ORIGIN[1], "text": "Hello World", "size": 48})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": text, "mode": "add"})).unwrap();
    h.state_mut().ui.properties_linked = false;
    h.run_steps(4);
    let (shown, letters) = (values(&h), ink(&h));
    assert!(near(&shown, &letters), "the joint box of the letters: {shown:?} and {letters:?}");
    let double = letters[2] * 2.0;
    type_into(&mut h, "Width", &double.to_string());
    assert!((ink(&h)[2] - double).abs() <= 2.0, "{} for {double}", ink(&h)[2]);
}

#[test]
fn a_joint_box_matching_the_text_box_still_scales_from_the_letters() {
    let mut h = line("Hello World");
    let text = h.state().session.active().unwrap().active_layer.unwrap();
    let [x0, y0, x1, y1] = settle(&mut h);
    // A diamond with strictly monotone sides reaches each bound at a vertex.
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let corners = [[x0, my], [mx, y0], [x1, my], [mx, y1]];
    let knots: [_; 4] = std::array::from_fn(|i| {
        let [x, y] = corners[i];
        let [px, py] = corners[(i + 3) % 4];
        let [nx, ny] = corners[(i + 1) % 4];
        json!({"anchor": [x, y], "in": [(3.0 * x + px) / 4.0, (3.0 * y + py) / 4.0], "out": [(3.0 * x + nx) / 4.0, (3.0 * y + ny) / 4.0]})
    });
    let shape = h.state_mut().run("shape.create", json!({"kind": "path", "path": {"subpaths": [{"knots": knots}]}})).unwrap();
    let shape = photocraft_doc::LayerId(shape["layer"].as_u64().unwrap());
    assert_eq!(super::current_frame(h.state_mut(), shape), Some([x0, y0, x1, y1]));
    h.state_mut().run("layer.select", json!({"layer": text.0, "mode": "add"})).unwrap();
    h.state_mut().ui.properties_linked = false;
    h.run_steps(4);
    assert!(near(&values(&h), &[x0, y0, x1 - x0, y1 - y0]));

    let [left, _, width, _] = ink(&h);
    let double = width * 2.0;
    type_into(&mut h, "Width", &double.to_string());
    let [resized_left, _, resized_width, _] = ink(&h);
    assert!((resized_width - double).abs() <= 2.0, "{resized_width} for {double}");
    assert!((resized_left - left).abs() <= 2.0, "{resized_left} for {left}");
}

#[test]
fn opening_free_transform_does_not_move_the_fields() {
    let mut h = line("Hello World");
    let before = values(&h);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some());
    assert_eq!(values(&h), before);
}

/// Not measured, so as before: the painted letters.
#[test]
fn other_type_keeps_the_letters_bounds() {
    for (what, params) in
        [("two lines", json!({"text": "Hello\nWorld"})), ("vertical", json!({"orientation": "vertical"})), ("paragraph", json!({"box": [100, 300, 400, 150]}))]
    {
        let h = harness(params);
        assert!(near(&values(&h), &ink(&h)), "{what}: {:?} and {:?}", values(&h), ink(&h));
    }
    let mut h = line("Hello World");
    h.state_mut().run("edit.transform", json!({"rotate": 90})).unwrap();
    h.run_steps(4);
    assert!(near(&values(&h), &ink(&h)), "turned: {:?} and {:?}", values(&h), ink(&h));
}

/// A typed position that is a part of a pixel off moves a pixel layer linked to the type by whole pixels: its hard edge
/// stays hard, as for any other move of it, and the layers stay together.
#[test]
fn a_typed_position_keeps_linked_pixels_whole() {
    let mut h = harness(json!({"x": 100.5}));
    let text = h.state().session.active().unwrap().active_layer.unwrap();
    let state = h.state_mut();
    let pixels = photocraft_doc::LayerId(state.run("layer.new.layer", json!({"name": "linked"})).unwrap()["layer"].as_u64().unwrap());
    state
        .session
        .edit("paint", |doc, _| {
            doc.layer_mut(pixels).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 40, 30), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    state.run("layer.select", json!({"layer": text.0})).unwrap();
    state.run("layer.select", json!({"layer": pixels.0, "mode": "add"})).unwrap();
    assert_eq!(state.run("layer.linkLayers", json!({})).unwrap()["linked"], true);
    state.run("layer.select", json!({"layer": text.0})).unwrap();
    let area = |h: &H| {
        let st = h.state().session.active().unwrap();
        let s = st.doc.layer(pixels).unwrap().surface().unwrap();
        let b = s.content_bounds();
        (b, s.pixel(b.x0, b.y0))
    };
    let (bounds, inside) = area(&h);
    h.run_steps(4);
    let [_, y, ..] = settle(&mut h);
    assert!((y - y.round()).abs() > 0.01, "the line's top {y} is a whole pixel");
    type_into(&mut h, "Y position", "90");
    let (moved, same) = area(&h);
    assert_eq!((moved.width(), moved.height()), (bounds.width(), bounds.height()), "{bounds:?} became {moved:?}");
    assert_eq!(same, inside, "the pixels' values changed");
    assert_ne!(moved, bounds, "the linked layer stayed");
}

/// A board's Lock position pins only the board, not the layers on it, so a typed position that is a part of a pixel off
/// still moves type on a locked board, by whole pixels like `layer.translate`, though `edit.transform` would refuse it.
#[test]
fn a_typed_position_moves_type_on_a_position_locked_board() {
    let mut h = harness(json!({"x": 100.5}));
    let text = h.state().session.active().unwrap().active_layer.unwrap();
    let state = h.state_mut();
    let board =
        photocraft_doc::LayerId(state.run("layer.new.artboard", json!({"name": "Board", "rect": [0, 0, 700, 500]})).unwrap()["layer"].as_u64().unwrap());
    state.run("layer.moveTo", json!({"layer": text.0, "target": board.0, "position": "into"})).unwrap();
    state.run("layer.select", json!({"layer": board.0})).unwrap();
    state.run("layer.lockLayers", json!({"position": true})).unwrap();
    state.run("layer.select", json!({"layer": text.0})).unwrap();
    assert!(photocraft_engine::transform_cmds::locked_for_transform(&state.session.active().unwrap().doc, text), "edit.transform refuses it");
    h.run_steps(4);
    let [x, ..] = settle(&mut h);
    assert!((x - x.round()).abs() > 0.01, "the box's left edge {x} is a whole pixel");
    type_into(&mut h, "X position", "111");
    let moved = settle(&mut h)[0];
    assert!((moved - (x + (111.0 - x).round())).abs() < 0.01, "X {x} became {moved}");
}
