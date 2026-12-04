//! Point-type origins and unpadded glyph edges as Smart Guides targets (#19858).

use super::{Axis, PhotocraftApp, SnapKind, targets};
use photocraft_doc::LayerId;
use photocraft_engine::snap::{point_type_guides, target_rect_of};
use serde_json::json;

#[test]
fn upright_point_type_offers_its_baseline_origin_and_rounded_glyph_edges() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 900, "height": 700})).expect("open the document");
    let created = app.run("type.create", json!({"x": 400.25, "y": 300.25, "text": "Hxg", "font": "Inter", "size": 60})).expect("create upright point type");
    let id = LayerId(created["layer"].as_u64().expect("the created layer id"));
    let st = app.session.active().expect("the active document");
    let layer = st.doc.layer(id).expect("the created type layer");
    let geometry = point_type_guides(&st.doc, layer).expect("point type geometry");
    let previous = target_rect_of(&st.doc, layer).expect("the old layer bounds");
    assert_eq!(geometry.origin, [400.25, 300.25]);
    let glyphs = geometry.glyphs.map(f64::round);
    assert_ne!(glyphs, previous, "round the glyph outline instead of using the padded layer bounds");

    let current = targets(&app, 0, &[]);
    for (along, origin, start) in [(Axis::Y, 400.25, 300.25), (Axis::X, 300.25, 400.25)] {
        let target = current.nearest(along, origin, 0.01).expect("the type origin is a target");
        assert_eq!((target.kind, target.position), (SnapKind::LayerEdge, origin));
        assert_eq!(target.span.expect("an anchored guide").0, start);
        assert!(targets(&app, 0, &[id]).nearest(along, origin, 0.01).is_none(), "the dragged text cannot snap to itself");
    }
    for (along, edge) in [(Axis::Y, glyphs[0]), (Axis::Y, glyphs[2]), (Axis::X, glyphs[1]), (Axis::X, glyphs[3])] {
        let target = current.nearest(along, edge, 0.01).expect("a rounded glyph edge is a target");
        assert_eq!((target.kind, target.position), (SnapKind::LayerEdge, edge));
    }
}
