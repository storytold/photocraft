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
