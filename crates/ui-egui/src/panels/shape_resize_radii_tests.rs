//! #31376: a new W or H of a rounded rectangle in Properties › Transform keeps its corner radii in pixels.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_doc::{LayerContent, LiveShape, ShapeLayer};
use serde_json::json;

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
    let before = shape(&h);
    for wrong in [json!({"scaleX": 50, "keepRadii": "yes"}), json!({"scaleX": 200, "scaleY": 200, "rotate": 45, "keepRadii": true})] {
        assert!(h.state_mut().run("edit.transform", wrong).is_err());
    }
    assert_eq!(shape(&h), before, "a refused transform changes nothing");
}

#[test]
fn only_the_transformed_shapes_keep_their_radii() {
    let mut h = harness(true);
    let app = h.state_mut();
    let first = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.create", json!({"kind": "roundedRect", "rect": [400, 300, 100, 80], "radius": 20})).unwrap();
    // Squeezed, its corners are not round any more: drawing it anew would show.
    app.run("edit.transform", json!({"scaleX": 100, "scaleY": 50})).unwrap();
    let live = |h: &H, id| match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(shape) => shape.clone(),
        _ => panic!("a shape layer"),
    };
    let active = shape(&h);
    h.state_mut().run("edit.transform", json!({"layers": [first.0], "scaleX": 200, "scaleY": 200, "keepRadii": true})).unwrap();
    let Some(LiveShape::Rect { radii, .. }) = live(&h, first).live else { panic!("a live rectangle") };
    assert_eq!((radii, shape(&h)), (RADII, active.clone()), "the listed one, and not the active one");
    h.state_mut().run("edit.transform", json!({"scaleX": 100, "scaleY": 100, "keepRadii": true})).unwrap();
    assert_eq!(shape(&h), active, "nothing to transform");
    // No radius describes the squeezed corners, so they scale as they do without the option.
    let wider = |h: &mut H, keep: bool| {
        h.state_mut().run("edit.transform", json!({"scaleX": 200, "scaleY": 100, "keepRadii": keep})).unwrap();
        let after = shape(h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        after
    };
    assert_eq!(wider(&mut h, true), wider(&mut h, false));

    h.state_mut()
        .session
        .edit("invert", |doc, _| {
            let LayerContent::Shape(shape) = &mut doc.layer_mut(first).unwrap().content else { panic!("a shape layer") };
            shape.path.inverted = true;
            Ok(())
        })
        .unwrap();
    h.state_mut().run("edit.transform", json!({"layers": [first.0], "scaleX": 50, "scaleY": 50, "keepRadii": true})).unwrap();
    assert!(live(&h, first).path.inverted, "the filled outside stays outside");
}

#[test]
fn a_move_alone_keeps_the_stored_outline() {
    let mut h = harness(true);
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    // The anchors and the control points are within 0.1 px of a fresh drawing's, yet not the same: a redraw would show.
    h.state_mut()
        .session
        .edit("bend", |doc, _| {
            let LayerContent::Shape(shape) = &mut doc.layer_mut(id).unwrap().content else { panic!("a shape layer") };
            shape.path.subpaths[0].knots[1].out_ctrl.x += 0.05;
            Ok(())
        })
        .unwrap();
    let moved = |h: &mut H, keep: bool| {
        h.state_mut().run("edit.transform", json!({"dx": 10, "dy": 5, "keepRadii": keep})).unwrap();
        let after = shape(h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        after
    };
    let kept = moved(&mut h, true);
    assert_eq!(kept, moved(&mut h, false), "a move is not a new size");
    assert_ne!(kept.path, photocraft_vector::shapes::live_path(&kept.live.unwrap()), "not drawn anew");
}

#[test]
fn a_bent_outline_scales_as_before() {
    let mut h = harness(true);
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    // The anchors are those of a fresh drawing, a control point is 3 px off: no radius describes this corner.
    h.state_mut()
        .session
        .edit("bend", |doc, _| {
            let LayerContent::Shape(shape) = &mut doc.layer_mut(id).unwrap().content else { panic!("a shape layer") };
            shape.path.subpaths[0].knots[1].out_ctrl.x += 3.0;
            Ok(())
        })
        .unwrap();
    let wider = |h: &mut H, keep: bool| {
        h.state_mut().run("edit.transform", json!({"scaleX": 200, "scaleY": 200, "keepRadii": keep})).unwrap();
        let after = shape(h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        after
    };
    assert_eq!(wider(&mut h, true), wider(&mut h, false));
}

#[test]
fn a_rectangle_in_a_transformed_group_keeps_its_radii() {
    let mut h = harness(true);
    let app = h.state_mut();
    let rect = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    assert_ne!(group, rect, "the group is the target");
    app.run("edit.transform", json!({"layer": group.0, "scaleX": 200, "scaleY": 200, "keepRadii": true})).unwrap();
    let LayerContent::Shape(inner) = &app.session.active().unwrap().doc.layer(rect).unwrap().content else { panic!("a shape layer") };
    let Some(LiveShape::Rect { radii, .. }) = &inner.live else { panic!("a live rectangle") };
    assert_eq!(*radii, RADII);
    assert_eq!(inner.path, photocraft_vector::shapes::live_path(inner.live.as_ref().unwrap()), "drawn with them");
}

#[test]
fn an_outline_with_one_knot_turned_round_scales_as_before() {
    let mut h = harness(true);
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    // Every knot has a partner in a fresh drawing, but this one has its handles the other way round: not one outline.
    h.state_mut()
        .session
        .edit("turn", |doc, _| {
            let LayerContent::Shape(shape) = &mut doc.layer_mut(id).unwrap().content else { panic!("a shape layer") };
            let knot = &mut shape.path.subpaths[0].knots[1];
            std::mem::swap(&mut knot.in_ctrl, &mut knot.out_ctrl);
            Ok(())
        })
        .unwrap();
    let wider = |h: &mut H, keep: bool| {
        h.state_mut().run("edit.transform", json!({"scaleX": 200, "scaleY": 200, "keepRadii": keep})).unwrap();
        let after = shape(h);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        after
    };
    assert_eq!(wider(&mut h, true), wider(&mut h, false));
}
