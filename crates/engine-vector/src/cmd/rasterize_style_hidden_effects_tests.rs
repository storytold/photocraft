//! #30590: Layer › Rasterize › Layer Style is there for a layer whose effects are hidden with the eye of its Effects
//! row. Nothing of them is drawn, so nothing is baked: the layer becomes pixels, loses the effects and looks as
//! before. A layer whose effects are each switched off is refused, as before.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::Session;

const ID: &str = "layer.rasterize.layerStyle";
const EYE: &str = "layer.setEffectsVisible";
const STROKE: &str = "layer.layerStyle.stroke";

fn stroke() -> serde_json::Value {
    json!({"size": 3, "position": "outside", "color": "#0000ff", "blend": "normal"})
}

/// A green shape layer with a 3 px blue outside stroke as its only effect, set to Multiply at 80 % over an orange
/// Background, so that its look depends on its blending.
fn stroked_shape() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.edit("Paint the Background", |doc, _| {
        let (canvas, fmt) = (doc.bounds(), doc.pixel_format());
        let orange = photocraft_raster::from_rgba(&fmt, [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0]);
        doc.layers[0].surface_mut().unwrap().fill_rect(canvas, &orange);
        Ok(())
    })
    .unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [16, 12, 24, 16], "fill": "#00ff00"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute(STROKE, stroke()).unwrap();
    s.execute("layer.setProps", json!({"blend": "multiply", "opacity": 0.8})).unwrap();
    (s, id)
}

fn picture(s: &Session) -> photocraft_compose::Buffer {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds())
}

/// The largest difference between two pictures, in any channel of any pixel.
fn apart(a: &photocraft_compose::Buffer, b: &photocraft_compose::Buffer) -> f32 {
    a.px.iter().zip(&b.px).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0, f32::max)
}

#[test]
fn a_layer_with_its_effects_row_hidden_becomes_pixels_that_look_the_same_without_the_effects() {
    let (mut s, id) = stroked_shape();
    // As on a layer read from a PSD file: style data kept beside the effects, which export writes back.
    s.edit("Keep Style Data", |doc, _| {
        doc.layer_mut(id).unwrap().psd_blocks.push((*b"lrFX", std::sync::Arc::new(vec![0; 4])));
        Ok(())
    })
    .unwrap();
    let shown = picture(&s);
    s.execute(EYE, json!({"visible": false})).unwrap();
    let hidden = picture(&s);
    assert!(apart(&shown, &hidden) > 0.5, "the eye of the Effects row hides the stroke");
    assert!(s.is_enabled(ID), "the entry is available while the effects are hidden");

    s.execute(ID, json!({})).unwrap();

    let l = s.active().unwrap().doc.layer(id).unwrap();
    assert!(matches!(l.content, LayerContent::Raster(_)), "the shape became pixels");
    assert!(l.effects.items.is_empty(), "the hidden effects went with the style");
    // Within one step of an 8-bit sample: the pixels are stored at the document's depth.
    let moved = apart(&hidden, &picture(&s));
    assert!(moved <= 1.0 / 255.0, "the picture changed by {moved}");
    assert!(!l.psd_blocks.iter().any(|(key, _)| matches!(key, b"lrFX" | b"lmfx")), "the style data kept for export went too");

    // The Effects row is on again, as on a layer that never had a style.
    s.execute(STROKE, stroke()).unwrap();
    assert!(apart(&hidden, &picture(&s)) > 0.5, "an effect added afterwards shows");
}

/// Not measured in the reference application, so today's refusal stays, whatever the Effects row's own eye says.
#[test]
fn a_layer_whose_effects_are_each_switched_off_is_refused_as_before() {
    for row_shown in [true, false] {
        let (mut s, id) = stroked_shape();
        s.execute(EYE, json!({"index": 0, "visible": false})).unwrap();
        s.execute(EYE, json!({"visible": row_shown})).unwrap();
        assert!(s.execute(ID, json!({"layer": id.0})).is_err(), "Effects row shown: {row_shown}");
    }
}
