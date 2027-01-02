//! #30586: Layer › Rasterize › Fill Content on a shape layer keeps the shape's path as a vector mask over its fill's pixels.

use photocraft_doc::{Layer, LayerContent};
use serde_json::{Value, json};

use crate::Session;

const COMMAND: &str = "layer.rasterize.fillContent";

/// A 60 x 40 document with a shape layer that `extra` completes, a rectangle from 10,10 to 30,30 with a stroke effect.
fn session(extra: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    let mut params = json!({"kind": "rect", "rect": [10, 10, 20, 20]});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("shape.create", params).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#0000ff"})).unwrap();
    s.edit("Advanced", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().advanced.vector_mask_hides_effects = true;
        Ok(())
    })
    .unwrap();
    s
}

fn layer(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn picture(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

#[test]
fn the_fill_covers_the_canvas_behind_the_shapes_path() {
    let gradient = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#00ff00"]], "angle": 0}});
    for (name, extra) in [
        ("solid", json!({"fill": "#ff0000"})),
        ("gradient", json!({"fill": gradient})),
        ("ellipse", json!({"kind": "ellipse", "fill": "#ff0000"})),
        ("aligned", json!({"rect": [10.4, 10.4, 19.7, 19.7], "useAlignedRendering": true, "fill": "#ff0000"})),
    ] {
        let mut s = session(extra);
        let (before, steps) = (picture(&s), s.active().unwrap().history.past_len());
        s.execute(COMMAND, json!({})).unwrap();
        let largest = before.iter().flatten().zip(picture(&s).iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(largest < 0.01, "{name}: the picture stays, {largest}");
        let LayerContent::Raster(pixels) = &layer(&s).content else { panic!("{name}: a pixel layer") };
        assert!([(0, 0), (59, 39), (20, 20)].iter().all(|(x, y)| pixels.pixel(*x, *y)[3] == 1.0), "{name}: the whole canvas");
        assert!(layer(&s).vector_mask.is_some() && !layer(&s).effects.items.is_empty(), "{name}");
        let history = &s.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Rasterize Fill Content")), "{name}");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(matches!(layer(&s).content, LayerContent::Shape(_)), "{name}");
    }
}

/// A shape of `size` px on an 8000 x 8000 canvas with a feather of 20 px.
fn feathered(size: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8000, "height": 8000})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [100, 100, size, size], "fill": "#ff0000"})).unwrap();
    s.edit("Feather", |doc, active| {
        let LayerContent::Shape(shape) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a shape") };
        shape.feather = 20.0;
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn a_feather_too_large_to_blur_at_once_is_refused_and_a_smaller_one_is_taken() {
    // The shape renderer draws the first with a hard edge, and a vector mask would blur it.
    let mut large = feathered(7000);
    let steps = large.active().unwrap().history.past_len();
    let error = large.execute(COMMAND, json!({})).unwrap_err().to_string();
    assert!(error.contains("feather"), "{error}");
    assert_eq!(large.active().unwrap().history.past_len(), steps);
    assert!(matches!(layer(&large).content, LayerContent::Shape(_)));
    let st = large.active().unwrap();
    assert!(crate::extra_cmds::shape_fill_refusal(&st.doc, layer(&large)).is_some());
    let small = feathered(1000);
    let st = small.active().unwrap();
    assert!(crate::extra_cmds::shape_fill_refusal(&st.doc, layer(&small)).is_none());
}

/// A shape without effects whose Transparency Shapes Layer is off and whose blend mode is `blend`.
fn shapeless_blended(blend: photocraft_color::BlendMode) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [10, 10, 20, 20], "fill": "#ff0000"})).unwrap();
    s.edit("Advanced", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.advanced.transparency_shapes = false;
        l.blend = blend;
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn a_special_blend_with_transparency_shapes_layer_off_is_refused_even_without_effects() {
    // The edge's alpha is Fill inside these blends, and a vector mask's coverage is not.
    let mut special = shapeless_blended(photocraft_color::BlendMode::ColorDodge);
    let steps = special.active().unwrap().history.past_len();
    let error = special.execute(COMMAND, json!({})).unwrap_err().to_string();
    assert!(error.contains("Transparency Shapes Layer"), "{error}");
    assert_eq!(special.active().unwrap().history.past_len(), steps);
    assert!(matches!(layer(&special).content, LayerContent::Shape(_)));
    let st = special.active().unwrap();
    assert!(crate::extra_cmds::shape_fill_refusal(&st.doc, layer(&special)).is_some());
    let mut plain = shapeless_blended(photocraft_color::BlendMode::Multiply);
    plain.execute(COMMAND, json!({})).unwrap();
    assert!(matches!(layer(&plain).content, LayerContent::Raster(_)));
}

#[test]
fn what_would_change_the_picture_is_refused_and_nothing_changes() {
    let mut second = session(json!({"fill": "#ff0000"}));
    let id = second.active().unwrap().active_layer.unwrap();
    second.execute("shape.create", json!({"kind": "rect", "rect": [40, 5, 10, 10], "addTo": id.0, "op": "combine"})).unwrap();
    let stroked = session(json!({"fill": "#ff0000", "stroke": {"width": 3, "color": "#000000"}}));
    // Effects follow the pixels afterwards, which end at the canvas and here are half transparent.
    let past = session(json!({"rect": [-5, 10, 20, 20], "fill": "#ff0000"}));
    let faded = session(json!({"fill": [1.0, 0.0, 0.0, 0.5]}));
    // A Gradient Overlay spans the shape, and effects of a layer that its transparency does not shape cover all of it.
    let mut overlay = session(json!({"fill": "#ff0000"}));
    overlay.execute("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#ffffff"], [1, "#000000"]]})).unwrap();
    let mut shapeless = session(json!({"fill": "#ff0000"}));
    shapeless
        .edit("Advanced", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().advanced.transparency_shapes = false;
            Ok(())
        })
        .unwrap();
    // No point to draw and no stop to colour with, as a damaged file can have.
    let damage = |s: &mut Session, change: fn(&mut photocraft_doc::ShapeLayer)| {
        s.edit("Damaged", |doc, active| {
            let LayerContent::Shape(shape) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a shape") };
            change(shape);
            Ok(())
        })
        .unwrap();
    };
    let mut empty = session(json!({"fill": "#ff0000"}));
    damage(&mut empty, |shape| shape.path.subpaths[0].knots.clear());
    let mut blank = session(json!({"fill": "#ff0000"}));
    blank.execute("layer.layerStyle.colorOverlay", json!({"color": "#0000ff"})).unwrap();
    damage(&mut blank, |shape| shape.fill = Some(photocraft_doc::Fill::gradient(Vec::new(), 0.0, 1.0, Default::default(), false)));
    let refused = [
        (empty, "empty"),
        (blank, "effects"),
        (stroked, "stroke"),
        (second, "single path"),
        (past, "effects"),
        (faded, "effects"),
        (overlay, "effects"),
        (shapeless, "effects"),
    ];
    for (mut s, reason) in refused {
        let steps = s.active().unwrap().history.past_len();
        let error = s.execute(COMMAND, json!({})).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
        assert_eq!(s.active().unwrap().history.past_len(), steps);
        assert!(matches!(layer(&s).content, LayerContent::Shape(_)));
    }
}
