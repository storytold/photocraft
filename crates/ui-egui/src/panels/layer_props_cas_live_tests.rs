//! #30957: Properties' W, H, X and Y follow the Content-Aware Scale box while it is dragged and after a value typed in
//! the options bar, as they do for Free Transform. The first case is the one measured in the reference application.
//!
//! The tests drive the whole window, so the panel's replay between frames is part of what they check.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use std::time::{Duration, Instant};

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

const LAYER: [f64; 4] = [600.0, 400.0, 0.0, 0.0];

/// An 800 x 600 document with a 600 x 400 pixel layer at 0,0, changed by `setup`, with Content-Aware Scale open on it.
fn scaling(setup: impl FnOnce(&mut PhotocraftApp) + 'static) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 600, "height": 400})).unwrap();
        app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        setup(&mut app);
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app
    });
    h.run_steps(5);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::cas_transform::COMMAND, json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()), "Content-Aware Scale is open");
    h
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

/// Types `text` in the options bar's `label` field.
fn type_in_bar(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.rect().min.y < 100.0 && n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the options bar has no {label} field"))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// Scales the box to half its width about its centre, as one finished edit.
fn halve_width(h: &mut H) {
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        let quarter = (b.quad[1].x - b.quad[0].x) / 4.0;
        for (corner, by) in [(0, quarter), (1, -quarter), (2, -quarter), (3, quarter)] {
            b.quad[corner].x += by;
        }
    });
    h.run_steps(4);
}

fn button(h: &mut H, at: [f64; 2], pressed: bool) {
    let pos = crate::canvas::testing::to_screen(h.state(), at);
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

/// Runs frames until `done`; the preview and the commit are worked out in the background.
fn wait(h: &mut H, what: &str, done: impl Fn(&PhotocraftApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(h.state()) {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
        h.run_steps(1);
    }
    h.run_steps(4);
}

#[test]
fn a_width_typed_in_the_options_bar_shows_at_once_and_escape_takes_it_back() {
    let mut h = scaling(|_| {});
    assert_eq!(values(&h), LAYER, "an unchanged box shows the layer's values");
    type_in_bar(&mut h, "Width", "50");
    let shown = values(&h);
    assert_eq!([shown[0], shown[2]], [300.0, 150.0], "W 50 % about the centre");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Escape closes the box");
    assert_eq!(values(&h), LAYER, "after Escape");
}

#[test]
fn the_values_follow_the_box_while_it_is_dragged() {
    let mut h = scaling(|_| {});
    button(&mut h, [600.0, 200.0], true);
    for (to, width) in [(500.0, 500.0), (400.0, 400.0)] {
        let pos = crate::canvas::testing::to_screen(h.state(), [to, 200.0]);
        h.event(Event::PointerMoved(pos));
        h.run_steps(3);
        assert!(h.state().ui.transform.as_ref().unwrap().session.dragging(), "the button is still down");
        assert_eq!([values(&h)[0], values(&h)[2]], [width, 0.0], "the right edge at {to}");
    }
    button(&mut h, [400.0, 200.0], false);
    assert_eq!([values(&h)[0], values(&h)[2]], [400.0, 0.0], "after the release");
}

#[test]
fn the_panel_shows_the_scaled_layer_after_the_commit() {
    let mut h = scaling(|_| {});
    halve_width(&mut h);
    let scaled = [300.0, 400.0, 150.0, 0.0];
    assert_eq!(values(&h), scaled, "while the box is open");
    wait(&mut h, "no live preview", |app| app.transform_preview.as_ref().and_then(|pv| pv.content_aware.as_ref()).is_none_or(|l| l.shown_serial().is_some()));
    crate::transform_tool::apply_box(h.state_mut());
    wait(&mut h, "the commit did not finish", |app| app.ui.transform.is_none());
    assert_eq!(values(&h), scaled, "after Enter");
}

/// Edges round as those of a Free Transform box: the left, right and bottom ones to the nearest pixel, the top one down.
#[test]
fn fractions_round_as_for_free_transform() {
    let mut h = scaling(|_| {});
    h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| {
        for (corner, x, y) in [(0, 66.7, 50.9), (1, 400.4, 50.9), (2, 400.4, 300.5), (3, 66.7, 300.5)] {
            (b.quad[corner].x, b.quad[corner].y) = (x, y);
        }
    });
    h.run_steps(4);
    assert_eq!(values(&h), [333.0, 251.0, 67.0, 50.0]);
}

/// Erased pixels keep their colour, so the box opens around them too while the panel shows the painted ones.
#[test]
fn a_box_around_other_pixels_than_the_panel_shows_keeps_the_committed_values() {
    let mut erased = scaling(|app| {
        app.session
            .edit("erase", |doc, active| {
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                for (x, y) in (400..600).flat_map(|x| (0..400).map(move |y| (x, y))) {
                    let [r, g, b, _] = surface.rgba(x, y);
                    surface.write_pixel(x, y, &[r, g, b, 0.0]);
                }
                Ok(())
            })
            .unwrap();
    });
    assert_eq!(values(&erased), [400.0, 400.0, 0.0, 0.0]);
    assert_eq!(erased.state().ui.transform.as_ref().unwrap().session.rect().width(), 600.0);
    halve_width(&mut erased);
    assert_eq!(values(&erased), [400.0, 400.0, 0.0, 0.0]);

    let mut deselected = scaling(|app| {
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    });
    deselected.state_mut().run("select.deselect", json!({})).unwrap();
    halve_width(&mut deselected);
    assert_eq!(values(&deselected), LAYER);
}

/// A selection and a mask were not measured: the panel keeps the committed values there.
#[test]
fn a_selection_or_a_mask_keeps_the_committed_values() {
    let selected: fn(&mut PhotocraftApp) = |app| {
        app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    };
    let masked: fn(&mut PhotocraftApp) = |app| {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.ui.mask_target = false;
    };
    for (what, setup) in [("a selection", selected), ("a layer mask", masked)] {
        let mut h = scaling(setup);
        let before = values(&h);
        halve_width(&mut h);
        assert_eq!(values(&h), before, "{what}");
    }
}
