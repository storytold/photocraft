//! Layer ▸ Smart Objects ▸ Convert to Layers keeps the size of type whose contents have another
//! resolution than the document (a 300 ppi file placed into a 72 ppi document). The unpacked type
//! kept its point size from the contents and was laid out at the document's resolution, so it
//! came out at 72 / 300 of its size, and larger the other way round.

use photocraft_doc::{Layer, LayerContent};
use photocraft_geom::{Affine, Rect};
use serde_json::json;

use crate::Session;

/// A 600 × 300 px PSD at 300 ppi holding one 40 pt type layer and nothing else, so the type alone
/// replaces the smart object.
fn type_psd() -> Vec<u8> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 300, "resolution": 300, "depth": 8, "background": "transparent"})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    s.execute("type.create", json!({"text": "Hello", "size": 40, "x": 40, "y": 200})).unwrap();
    s.execute("layer.delete", json!({"layer": empty.0})).unwrap();
    photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes
}

/// A 400 × 300 px document at 72 ppi with `type_psd` placed in it, which scales it by 72 / 300 to
/// keep its physical size.
fn placed() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "depth": 8})).unwrap();
    crate::file_cmds::place_bytes(&mut s, "Type.psd", type_psd(), None, &json!({})).unwrap();
    assert!(matches!(active_layer(&s).content, LayerContent::Smart(_)), "the place made a smart object");
    s
}

fn active_layer(s: &Session) -> Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().clone()
}

/// The pixels a smart object or type layer shows.
fn ink(l: &Layer) -> Rect {
    match &l.content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().covered_bounds(),
        LayerContent::Text(t) => t.cache.as_ref().unwrap().covered_bounds(),
        other => panic!("neither a smart object nor type: {other:?}"),
    }
}

/// Every edge of `a` within `tol` px of `b`'s.
fn near(a: Rect, b: Rect, tol: i32) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() <= tol)
}

/// Converts the active smart object and checks that the type it unpacks covers what the smart
/// object showed, also once laid out again (as any edit of the text does).
fn converts_at_the_same_size(mut s: Session) {
    let before = ink(&active_layer(&s));
    assert!(!before.is_empty());
    let r = s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap();
    assert_eq!(r["group"], false, "the one type layer replaces the smart object");
    let l = active_layer(&s);
    let LayerContent::Text(t) = &l.content else { panic!("not type: {:?}", l.content) };
    let after = ink(&l);
    assert!(near(after, before, 2), "the unpacked type covers {after:?}, the smart object showed {before:?}");
    let mut again = t.clone();
    crate::type_cmds::refresh(&s.active().unwrap().doc, &mut again);
    let relaid = again.cache.as_ref().unwrap().covered_bounds();
    assert!(near(relaid, before, 2), "laid out again, the type covers {relaid:?}, the smart object showed {before:?}");
}

#[test]
fn convert_to_layers_keeps_the_size_of_type_from_a_higher_resolution_file() {
    converts_at_the_same_size(placed());
}

/// At 100% (a whole-pixel placement) Convert to Layers shifts the type without laying it out, but
/// its next layout must still keep the size.
#[test]
fn convert_to_layers_at_full_size_keeps_the_size_of_type_from_a_higher_resolution_file() {
    let mut s = placed();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("At 100%", |doc, _| {
        let mut l = doc.layer(id).unwrap().clone();
        let LayerContent::Smart(sm) = &mut l.content else { panic!("not a smart object: {:?}", l.content) };
        sm.transform = Affine::translate(-100.0, -20.0);
        crate::smart_cmds::refresh_layer(doc, &mut l)?;
        *doc.layer_mut(id).unwrap() = l;
        Ok(())
    })
    .unwrap();
    converts_at_the_same_size(s);
}
