//! #17888: while a Free Transform box is open on one pixel layer or smart object, Properties' W, H, X and Y show the
//! whole-pixel bounds of the box as it is now, also during a drag. A live shape and the selected pixels of a layer
//! keep the layer's committed values. The expected numbers are the ones measured in the reference application.
//!
//! The tests drive the whole window, so the panel's replay between frames is part of what they check.

use craft::behavior::geometry::BoxState;
use craft::behavior::kurbo::Point;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document whose active layer `setup` makes, under the Move tool, with Properties in the window.
fn harness(setup: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        setup(&mut app);
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app
    });
    h.run_steps(5);
    h
}

/// A pixel layer filled over `[x, y, w, h]`.
fn pixels(app: &mut PhotocraftApp, [x, y, w, h]: [u32; 4]) {
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
    app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

fn invoke(h: &mut H, id: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
    h.run_steps(4);
}

fn open(h: &mut H) {
    invoke(h, "edit.freeTransform", json!({}));
    assert!(h.state().ui.transform.is_some(), "Free Transform is open");
}

/// Properties' W, H, X and Y (the options bar's fields of the same names stand at the window's top).
fn values(h: &H) -> [f64; 4] {
    ["Width", "Height", "X position", "Y position"].map(|label| {
        h.query_all_by_role_and_label(Role::SpinButton, label)
            .find(|node| node.rect().min.y > 100.0)
            .unwrap_or_else(|| panic!("Properties shows no {label} field"))
            .accesskit_node()
            .numeric_value()
            .unwrap_or_else(|| panic!("{label} shows no value"))
    })
}

/// Moves the box as one finished edit.
fn edit(h: &mut H, f: impl FnOnce(&mut BoxState)) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(f);
    h.run_steps(4);
}

/// Puts the box's corner `corner` at `to`, as a Distort of that corner.
fn distort(h: &mut H, corner: usize, to: [f64; 2]) {
    edit(h, |b| b.quad[corner] = Point::new(to[0], to[1]));
}

fn button(h: &mut H, at: [f64; 2], pressed: bool, modifiers: Modifiers) {
    let pos = crate::canvas::testing::to_screen(h.state(), at);
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(3);
}

fn done(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::transform_tool::commit(h.state_mut());
    // A commit in the background answers in a later frame.
    for _ in 0..200 {
        if h.state().ui.transform.is_none() && h.state().session.active_job().is_none() {
            break;
        }
        ctx.request_repaint();
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Done closes the box");
}

fn cancel(h: &mut H) {
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Cancel closes the box");
}

#[test]
fn a_corner_drag_on_a_pixel_layer_moves_the_values_while_it_runs() {
    let mut h = harness(|app| pixels(app, [100, 100, 200, 150]));
    let before = [200.0, 150.0, 100.0, 100.0];
    assert_eq!(values(&h), before);
    open(&mut h);
    assert_eq!(values(&h), before, "an unchanged box shows the layer's values");

    // Shift frees the corner from the box's proportions.
    let mods = Modifiers::SHIFT;
    h.event(Event::ModifiersChanged(mods));
    button(&mut h, [300.0, 250.0], true, mods);
    for at in [[320.0, 270.0], [350.0, 300.0]] {
        let pos = crate::canvas::testing::to_screen(h.state(), at);
        h.event(Event::PointerMoved(pos));
        h.run_steps(3);
    }
    assert!(h.state().ui.transform.as_ref().unwrap().session.dragging(), "the button is still down");
    let dragged = [250.0, 200.0, 100.0, 100.0];
    assert_eq!(values(&h), dragged, "during the drag");
    button(&mut h, [350.0, 300.0], false, mods);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(values(&h), dragged, "after the release");

    edit(&mut h, |b| {
        b.pivot = Point::new(225.0, 200.0);
        *b = b.turned_about_pivot(30f64.to_radians());
    });
    assert_eq!(values(&h), [316.0, 299.0, 67.0, 50.0], "turned 30 degrees about its centre");

    cancel(&mut h);
    assert_eq!(values(&h), before, "Cancel brings back the values from before the box");
}

/// The other measured turn: 125 % about the centre, then 30 degrees. It tells the edges' rounding apart from rounding
/// outward or inward.
#[test]
fn the_edges_round_as_measured() {
    let mut h = harness(|app| pixels(app, [100, 100, 200, 150]));
    open(&mut h);
    edit(&mut h, |b| *b = b.scaled_about_pivot(1.25, 1.25));
    assert_eq!(values(&h), [250.0, 188.0, 75.0, 81.0]);
    edit(&mut h, |b| *b = b.turned_about_pivot(30f64.to_radians()));
    assert_eq!(values(&h), [310.0, 288.0, 45.0, 31.0]);
}

/// The box and the values are those of the whole layer, as measured on a layer whose mask hides its right half.
#[test]
fn a_masked_layer_shows_the_bounds_of_all_its_pixels() {
    let mut h = harness(|app| {
        pixels(app, [100, 100, 200, 150]);
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 600})).unwrap();
        app.run("layer.layerMask.revealSelection", json!({})).unwrap();
        // The new mask is the target, on its own page; the layer's pixels bring back the Transform section.
        app.ui.mask_target = false;
    });
    let before = [200.0, 150.0, 100.0, 100.0];
    assert_eq!(values(&h), before);
    open(&mut h);
    let framed = h.state().ui.transform.as_ref().unwrap().rect_array();
    assert_eq!(framed, [100.0, 100.0, 300.0, 250.0], "the box frames all of the layer's pixels, the hidden half too");
    edit(&mut h, |b| b.quad = [[100.0, 100.0], [350.0, 100.0], [350.0, 300.0], [100.0, 300.0]].map(|[x, y]| Point::new(x, y)));
    assert_eq!(values(&h), [250.0, 200.0, 100.0, 100.0]);
    edit(&mut h, |b| {
        b.pivot = Point::new(225.0, 200.0);
        *b = b.turned_about_pivot(30f64.to_radians());
    });
    let turned = [316.0, 299.0, 67.0, 50.0];
    assert_eq!(values(&h), turned);
    invoke(&mut h, "edit.transform.warp", json!({}));
    assert!(h.state().ui.transform.as_ref().unwrap().session.warp().is_some(), "Warp mode is on");
    assert_eq!(values(&h), turned, "Warp mode keeps them");
    cancel(&mut h);
    assert_eq!(values(&h), before);
}

#[test]
fn a_distorted_box_shows_its_bounds_and_warp_mode_keeps_them() {
    let mut h = harness(|app| pixels(app, [100, 350, 100, 100]));
    open(&mut h);
    distort(&mut h, 2, [250.0, 480.0]);
    let bounds = [150.0, 130.0, 100.0, 350.0];
    assert_eq!(values(&h), bounds);
    invoke(&mut h, "edit.transform.warp", json!({}));
    assert!(h.state().ui.transform.as_ref().unwrap().session.warp().is_some(), "Warp mode is on");
    assert_eq!(values(&h), bounds, "Warp mode keeps the box's bounds");
}

/// Skew of a side and Perspective of a corner, each as a drag in the mode its Transform menu entry opens.
#[test]
fn skew_and_perspective_show_the_boxs_bounds() {
    for (id, from, to, bounds) in [
        ("edit.transform.skew", [200.0, 400.0], [200.0, 440.0], [100.0, 140.0, 100.0, 350.0]),
        // The bottom left corner mirrors the dragged one.
        ("edit.transform.perspective", [200.0, 450.0], [230.0, 450.0], [160.0, 100.0, 70.0, 350.0]),
    ] {
        let mut h = harness(|app| pixels(app, [100, 350, 100, 100]));
        invoke(&mut h, id, json!({}));
        button(&mut h, from, true, Modifiers::NONE);
        for part in [0.5, 1.0] {
            let at = [from[0] + (to[0] - from[0]) * part, from[1] + (to[1] - from[1]) * part];
            let pos = crate::canvas::testing::to_screen(h.state(), at);
            h.event(Event::PointerMoved(pos));
            h.run_steps(3);
        }
        assert!(h.state().ui.transform.as_ref().unwrap().session.dragging(), "{id}: the button is still down");
        assert_eq!(values(&h), bounds, "{id}: during the drag");
        button(&mut h, to, false, Modifiers::NONE);
        assert_eq!(values(&h), bounds, "{id}: after the release");
    }
}

#[test]
fn a_smart_object_follows_its_box_and_shows_the_result_after_done() {
    let mut h = harness(|app| {
        pixels(app, [400, 100, 150, 150]);
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    });
    let before = [150.0, 150.0, 400.0, 100.0];
    assert_eq!(values(&h), before);
    open(&mut h);
    assert_eq!(values(&h), before, "an unchanged box shows the object's values");
    let scale = |b: &mut BoxState| b.quad = [[400.0, 100.0], [600.0, 100.0], [600.0, 300.0], [400.0, 300.0]].map(|[x, y]| Point::new(x, y));
    edit(&mut h, scale);
    let scaled = [200.0, 200.0, 400.0, 100.0];
    assert_eq!(values(&h), scaled);

    // Warp mode's session frames the object where it was; the values stay the box's.
    invoke(&mut h, "edit.transform.warp", json!({}));
    assert!(h.state().ui.transform.as_ref().unwrap().session.warp().is_some(), "Warp mode is on");
    assert_eq!(values(&h), scaled, "Warp mode keeps the box's bounds");
    cancel(&mut h);
    assert_eq!(values(&h), before);

    open(&mut h);
    edit(&mut h, scale);
    done(&mut h);
    assert_eq!(values(&h), scaled, "Done shows the committed result");
}

#[test]
fn a_live_shape_keeps_its_committed_values() {
    let mut h = harness(|app| {
        app.run("shape.create", json!({"kind": "rect", "rect": [300, 350, 200, 150], "fill": "#cc6644"})).unwrap();
    });
    let before = values(&h);
    assert_eq!(before, [200.0, 150.0, 300.0, 350.0]);
    open(&mut h);
    edit(&mut h, |b| *b = b.scaled_about_pivot(1.25, 1.25));
    assert_eq!(values(&h), before);
}

#[test]
fn selected_pixels_of_a_layer_keep_the_layers_values() {
    let mut h = harness(|app| {
        pixels(app, [100, 350, 100, 100]);
        app.run("select.rect", json!({"x": 120, "y": 370, "width": 50, "height": 50})).unwrap();
    });
    let before = [100.0, 100.0, 100.0, 350.0];
    assert_eq!(values(&h), before);
    open(&mut h);
    edit(&mut h, |b| *b = b.scaled_about_pivot(2.0, 2.0));
    assert_eq!(values(&h), before);
}

/// The top edge belongs to the pixel it is in up to the next whole pixel; only a rounding error short of one counts as
/// on it.
#[test]
fn a_top_edge_just_short_of_a_pixel_shows_the_pixel_it_is_in() {
    let mut h = harness(|app| pixels(app, [100, 100, 200, 150]));
    open(&mut h);
    let top = |y: f64| move |b: &mut BoxState| b.quad = [[100.0, y], [300.0, y], [300.0, 250.0], [100.0, 250.0]].map(|[x, y]| Point::new(x, y));
    edit(&mut h, top(100.995));
    assert_eq!(values(&h), [200.0, 150.0, 100.0, 100.0]);
    edit(&mut h, top(101.0 - 1e-6));
    assert_eq!(values(&h), [200.0, 149.0, 100.0, 101.0]);
}

/// A generative layer moves whole even with a selection, so its values follow the box.
#[test]
fn a_generative_layer_follows_its_box_with_a_selection() {
    let mut h = harness(|app| {
        pixels(app, [100, 350, 100, 100]);
        app.session
            .edit("Generative", |doc, active| {
                let layer = doc.layer_mut((*active).unwrap()).unwrap();
                let shown = layer.surface().unwrap().clone();
                layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown])));
                Ok(())
            })
            .unwrap();
        app.run("select.rect", json!({"x": 120, "y": 370, "width": 50, "height": 50})).unwrap();
    });
    // its variations stand above Transform, so the fields need a taller window to be in view
    h.set_size(vec2(1400.0, 1300.0));
    h.run_steps(5);
    assert_eq!(values(&h), [100.0, 100.0, 100.0, 350.0]);
    open(&mut h);
    edit(&mut h, |b| *b = b.scaled_about_pivot(2.0, 2.0));
    assert_eq!(values(&h), [200.0, 200.0, 50.0, 300.0]);
}
