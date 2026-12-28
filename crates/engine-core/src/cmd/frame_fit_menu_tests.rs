use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::{Point, Rect};
use serde_json::json;

use crate::Session;

const FIT: &str = "layer.frame.fit";

fn image_frame(content: Rect, shape: &str, placed: bool) -> (Session, LayerId, LayerId) {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    let child = session
        .edit("Image fixture", |doc, _| {
            let mut image = Layer::raster("Image", doc.pixel_format());
            image.surface_mut().unwrap().fill_rect(content, &[0.8, 0.2, 0.1, 1.0]);
            let id = image.id;
            doc.layers.push(image);
            Ok(id)
        })
        .unwrap();
    let mut params = json!({"x": 80, "y": 80, "width": 340, "height": 240, "shape": shape});
    if placed {
        params["layer"] = json!(child.0);
    }
    let frame = LayerId(session.execute("layer.new.frame", params).unwrap()["layer"].as_u64().unwrap());
    if !placed {
        session
            .edit("Legacy raster frame content", |doc, _| {
                let raster = doc.remove(child).unwrap();
                super::put_content(doc, frame, raster)
            })
            .unwrap();
    }
    (session, frame, child)
}

fn smart_corners(session: &Session, child: LayerId) -> [Point; 2] {
    let doc = &session.active().unwrap().doc;
    let LayerContent::Smart(smart) = &doc.layer(child).unwrap().content else { panic!("expected Smart Object frame content") };
    let [x0, y0, x1, y1] = crate::smart_cmds::source_box(doc, smart).unwrap();
    [smart.transform.apply(Point::new(x0, y0)), smart.transform.apply(Point::new(x1, y1))]
}

#[test]
fn rectangle_image_fit_actions_take_measured_bounds_in_one_named_step() {
    let cases = [
        (None, Rect::new(100, 100, 400, 300), Rect::new(70, 80, 430, 320), Rect::new(80, 80, 420, 320), "Fill Content Proportionally"),
        (Some("frameToContent"), Rect::new(100, 100, 400, 300), Rect::new(100, 100, 400, 300), Rect::new(100, 100, 400, 300), "Fit Frame to Content"),
        (Some("centerContent"), Rect::new(100, 100, 280, 220), Rect::new(160, 140, 340, 260), Rect::new(80, 80, 420, 320), "Center Content"),
    ];
    for (mode, original, image, enclosing, label) in cases {
        let (mut session, frame, child) = image_frame(original, "rectangle", true);
        let before = smart_corners(&session, child);
        let steps = session.active().unwrap().history.past_len();
        let journal = session.journal.len();
        let mut params = json!({"layer": frame.0});
        if let Some(mode) = mode {
            params["mode"] = json!(mode);
        }
        let result = session.execute(FIT, params).unwrap();
        assert_eq!(result["layer"], frame.0);
        assert_eq!(result["content"], child.0);
        let state = session.active().unwrap();
        assert_eq!(state.active_layer, Some(frame));
        assert_eq!(state.selected_layers(), [frame]);
        assert_eq!(state.history.past_len(), steps + 1);
        assert_eq!(state.history.undo_label(), Some(label));
        assert_eq!(session.journal.len(), journal + 1);
        assert_eq!(session.journal[journal].0, FIT);
        assert_eq!(state.doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds(), enclosing);
        let [min, max] = smart_corners(&session, child);
        for (actual, wanted) in [min.x, min.y, max.x, max.y].into_iter().zip([image.x0, image.y0, image.x1, image.y1]) {
            assert!((actual - f64::from(wanted)).abs() < 1e-6, "{mode:?}: {actual} vs {wanted}");
        }
        assert!(session.undo());
        assert_eq!(smart_corners(&session, child), before);
        assert_eq!(session.active().unwrap().doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(80, 80, 420, 320));
    }
}

#[test]
fn filling_a_raster_frame_keeps_linked_layers_together() {
    let (mut session, frame, child) = image_frame(Rect::new(100, 100, 400, 300), "rectangle", false);
    let partner = session
        .edit("Linked raster fixture", |doc, _| {
            let mut partner = Layer::raster("Linked raster", doc.pixel_format());
            partner.surface_mut().unwrap().fill_rect(Rect::new(150, 150, 200, 200), &[0.1, 0.8, 0.2, 1.0]);
            partner.link_group = Some(1);
            doc.layer_mut(child).unwrap().link_group = partner.link_group;
            let id = partner.id;
            doc.layers.push(partner);
            Ok(id)
        })
        .unwrap();
    let surface = |session: &Session, id: LayerId| session.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
    let child_before = surface(&session, child);
    let partner_before = surface(&session, partner);
    let steps = session.active().unwrap().history.past_len();
    session.execute(FIT, json!({"layer": frame.0})).unwrap();
    let state = session.active().unwrap();
    assert_eq!(state.history.past_len(), steps + 1);
    assert_eq!(state.history.undo_label(), Some("Fill Content Proportionally"));
    assert_eq!(state.selected_layers(), [frame]);
    assert_eq!(state.doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(80, 80, 420, 320));
    for (id, want) in [(child, Rect::new(70, 80, 430, 320)), (partner, Rect::new(130, 140, 190, 200))] {
        let got = surface(&session, id).content_bounds();
        // Bicubic resampling can extend a painted edge by a pixel.
        let near = [(got.x0, want.x0), (got.y0, want.y0), (got.x1, want.x1), (got.y1, want.y1)].iter().all(|(a, b)| (a - b).abs() <= 1);
        assert!(near, "{got:?} vs {want:?}");
    }
    assert!(session.undo());
    assert!(surface(&session, child) == child_before);
    assert!(surface(&session, partner) == partner_before);

    session
        .edit("Lock linked layer", |doc, _| {
            doc.layer_mut(partner).unwrap().locks.position = true;
            Ok(())
        })
        .unwrap();
    let steps = session.active().unwrap().history.past_len();
    let err = session.execute(FIT, json!({"layer": frame.0})).unwrap_err();
    assert!(err.to_string().contains("Linked raster"));
    assert_eq!(session.active().unwrap().history.past_len(), steps);
    assert!(surface(&session, child) == child_before);
    assert!(surface(&session, partner) == partner_before);
}

#[derive(Clone, Copy, Debug)]
enum SmartPlacement {
    Affine,
    Perspective,
    Warp,
}

fn linked_smart_frame(placement: SmartPlacement) -> (Session, LayerId, LayerId, LayerId) {
    let (mut session, frame, child) = image_frame(Rect::new(100, 100, 400, 300), "rectangle", true);
    session.execute("layer.select", json!({"layer": child.0})).unwrap();
    match placement {
        SmartPlacement::Affine => {}
        SmartPlacement::Perspective => {
            session
                .execute("edit.transform", json!({"layer": child.0, "rect": [100, 100, 400, 300], "quad": [[110, 120], [360, 105], [390, 275], [95, 290]]}))
                .unwrap();
        }
        SmartPlacement::Warp => {
            session.execute("layer.smartObjects.warp", json!({"layer": child.0, "style": "arc", "bend": 30})).unwrap();
        }
    }
    let doc = &session.active().unwrap().doc;
    let LayerContent::Smart(smart) = &doc.layer(child).unwrap().content else { panic!("expected Smart Object frame content") };
    assert_eq!(smart.perspective.is_some(), matches!(placement, SmartPlacement::Perspective));
    assert_eq!(smart.warp.is_some(), matches!(placement, SmartPlacement::Warp));
    assert!(crate::smart_cmds::source_box(doc, smart).is_some(), "the placed source is available in every case");
    session.execute("layer.select", json!({"layer": frame.0})).unwrap();
    let partner = session
        .edit("Linked Smart Object fixture", |doc, _| {
            let mut partner = Layer::raster("Linked partner", doc.pixel_format());
            partner.surface_mut().unwrap().fill_rect(Rect::new(150, 150, 200, 200), &[0.1, 0.8, 0.2, 1.0]);
            partner.link_group = Some(1);
            doc.layer_mut(child).unwrap().link_group = partner.link_group;
            let id = partner.id;
            doc.layers.push(partner);
            Ok(id)
        })
        .unwrap();
    (session, frame, child, partner)
}

#[test]
fn filling_perspective_and_warped_smart_content_takes_linked_layers_along() {
    for placement in [SmartPlacement::Perspective, SmartPlacement::Warp] {
        let (mut session, frame, child, partner) = linked_smart_frame(placement);
        let before = session.active().unwrap();
        let doc = before.doc.clone();
        let steps = before.history.past_len();

        let result = session.execute(FIT, json!({"layer": frame.0})).unwrap();
        assert_eq!(result["content"], child.0);
        let state = session.active().unwrap();
        assert_eq!(state.history.past_len(), steps + 1);
        assert_eq!(state.history.undo_label(), Some("Fill Content Proportionally"));
        assert_eq!(state.selected_layers(), [frame]);
        assert_eq!(state.doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(80, 80, 420, 320));
        for id in [child, partner] {
            let original = doc.layer(id).unwrap().surface().unwrap().content_bounds();
            let fitted = state.doc.layer(id).unwrap().surface().unwrap().content_bounds();
            assert_ne!(fitted, original, "{placement:?}: Fill moves {id:?}");
        }

        assert!(session.undo());
        let state = session.active().unwrap();
        assert_eq!(state.history.past_len(), steps);
        for id in [child, partner] {
            assert!(state.doc.layer(id).unwrap().surface() == doc.layer(id).unwrap().surface(), "{placement:?}: Undo restores {id:?}");
        }

        session
            .edit("Lock linked partner", |doc, _| {
                doc.layer_mut(partner).unwrap().locks.position = true;
                Ok(())
            })
            .unwrap();
        let before = session.active().unwrap();
        let locked = before.doc.clone();
        let steps = before.history.past_len();
        let err = session.execute(FIT, json!({"layer": frame.0})).unwrap_err();
        assert!(err.to_string().contains("Linked partner"), "{placement:?}: {err}");
        let state = session.active().unwrap();
        assert_eq!(state.history.past_len(), steps);
        assert!(std::sync::Arc::ptr_eq(&state.doc, &locked), "{placement:?}: the failed Fill leaves both layers untouched");
    }
}

#[test]
fn smart_frame_actions_without_link_expansion_leave_the_partner_in_place() {
    for (placement, mode) in
        [(SmartPlacement::Affine, "contentToFrame"), (SmartPlacement::Warp, "centerContent"), (SmartPlacement::Perspective, "frameToContent")]
    {
        let (mut session, frame, _, partner) = linked_smart_frame(placement);
        let before = session.active().unwrap().doc.layer(partner).unwrap().surface().unwrap().clone();
        session.execute(FIT, json!({"layer": frame.0, "mode": mode})).unwrap();
        let state = session.active().unwrap();
        assert!(state.doc.layer(partner).unwrap().surface().unwrap() == &before, "{placement:?}, {mode}: the partner stays put");
    }
}

#[test]
fn selected_raster_and_nonrectangle_keep_their_legacy_fit_routes() {
    let (mut session, frame, child) = image_frame(Rect::new(100, 100, 400, 300), "rectangle", false);
    assert!(matches!(session.active().unwrap().doc.layer(child).unwrap().content, LayerContent::Raster(_)));
    session.execute("select.rect", json!({"x": 120, "y": 130, "width": 20, "height": 30})).unwrap();
    let result = session.execute(FIT, json!({"layer": frame.0, "mode": "frameToContent"})).unwrap();
    let state = session.active().unwrap();
    assert_eq!(result["layer"], frame.0);
    assert_eq!(result["content"], child.0);
    assert_eq!(result["frame"], json!([120, 130, 20, 30]));
    assert_eq!(state.doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds(), Rect::new(120, 130, 140, 160));
    assert!(matches!(state.doc.layer(child).unwrap().content, LayerContent::Raster(_)));
    assert_eq!(state.history.undo_label(), Some("Frame Properties"));

    let (mut session, frame, _) = image_frame(Rect::new(100, 100, 400, 300), "ellipse", true);
    assert!(!super::has_image_fit_menu(session.active().unwrap().doc.layer(frame).unwrap()));
    assert!(session.execute(FIT, json!({"layer": frame.0, "mode": "centerContent"})).is_err());
    session.execute(FIT, json!({"layer": frame.0})).unwrap();
    assert_eq!(session.active().unwrap().history.undo_label(), Some("Fit Content to Frame"));
}
