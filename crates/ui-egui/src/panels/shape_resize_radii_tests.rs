//! #31376: a new W or H of a rounded rectangle in Properties › Transform keeps its corner radii in pixels.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::{LayerContent, LiveShape, ShapeLayer};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const RADII: [f64; 4] = [25.0, 30.0, 35.0, 40.0];

/// The issue's rectangle of 200 x 120 px, with the link between W and H on or off.
fn harness(linked: bool) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("shape.create", json!({"kind": "roundedRect", "rect": [100, 100, 200, 120], "radii": RADII, "fill": "#cc6644"})).unwrap();
        app.ui.properties_linked = linked;
        app
    });
    h.run_steps(5);
    h
}

fn shape(h: &H) -> ShapeLayer {
    let st = h.state().session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    shape.clone()
}

/// The size and the radii of the live rectangle.
fn rectangle(h: &H) -> ([f64; 2], [f64; 4]) {
    let Some(LiveShape::Rect { rect, radii }) = shape(h).live else { panic!("a live rectangle") };
    ([rect[2].round(), rect[3].round()], radii.map(|r| (r * 100.0).round() / 100.0))
}

/// Types `text` into the panel's field `label`, which stands below the options bar, and presses Tab.
fn type_in_panel(h: &mut H, label: &str, text: &str) {
    let at = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0).expect("the panel's field").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

#[test]
fn a_typed_size_keeps_the_radii() {
    for (linked, wide, low) in [(true, [400.0, 240.0], [100.0, 60.0]), (false, [400.0, 120.0], [400.0, 60.0])] {
        let mut h = harness(linked);
        type_in_panel(&mut h, "Width", "400");
        assert_eq!(rectangle(&h), (wide, RADII), "link {linked}");
        assert_eq!(shape(&h).path, photocraft_vector::shapes::live_path(&shape(&h).live.unwrap()), "drawn with them");
        // 60 px are too low for 25 + 40: the field keeps the radii, the drawing limits them.
        type_in_panel(&mut h, "Height", "60");
        assert_eq!(rectangle(&h), (low, RADII), "link {linked}");
        let heights: Vec<f64> = shape(&h).path.subpaths.iter().flat_map(|s| &s.knots).map(|knot| knot.anchor.y).collect();
        assert!(heights.iter().all(|y| (99.9..=160.1).contains(y)), "inside the rectangle: {heights:?}");
    }
}

#[test]
fn other_transforms_scale_the_radii_as_before() {
    let mut h = harness(true);
    h.state_mut().run("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
    assert_eq!(rectangle(&h).1, RADII.map(|r| r * 2.0), "Free Transform");
    let wrong: Value = json!({"scaleX": 50, "keepRadii": "yes"});
    assert!(h.state_mut().run("edit.transform", wrong).is_err());
}
