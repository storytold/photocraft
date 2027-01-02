//! #28189: Convert to Smart Object moves a generative layer's variations into the contents'
//! coordinates along with the pixels it shows.

use photocraft_doc::{Generative, LayerContent, SmartSource};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use super::*;

#[test]
fn generative_variations_stay_under_the_shown_pixels_in_the_contents() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Generative Fill", |doc, active| {
        let fmt = doc.pixel_format();
        let variation = |color: [f32; 4]| {
            let mut v = Surface::new(fmt);
            v.fill_rect(Rect::new(20, 20, 60, 60), &color);
            v
        };
        let shown = variation([1.0, 0.0, 0.0, 1.0]);
        let hidden = variation([0.0, 0.0, 1.0, 1.0]);
        let l = doc.layer_mut(active.unwrap()).unwrap();
        *l.surface_mut().unwrap() = shown.clone();
        l.generative = Some(Arc::new(Generative::new("a cloud", vec![shown, hidden])));
        Ok(())
    })
    .unwrap();

    let so = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(LayerId(so)).unwrap().content else {
        panic!("expected a smart object");
    };
    let SmartSource::Embedded { file_name, bytes } = &sm.source else {
        panic!("expected embedded contents");
    };
    let inner = decode_source(file_name, bytes, None).unwrap();

    let layer = &inner.layers[0];
    let shown = layer.surface().unwrap().content_bounds();
    let variations = &layer.generative.as_ref().unwrap().variations;
    assert_eq!(variations.len(), 2);
    for v in variations {
        assert_eq!(v.content_bounds(), shown);
    }
}
