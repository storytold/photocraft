//! An empty pixel target must leave Offset out of history and Last Filter (#31300).

use std::sync::Arc;

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const OFFSET: &str = "filter.other.offset";

fn layers() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let paint = s.active().unwrap().active_layer.unwrap();
    s.edit("square", |doc, _| {
        doc.layer_mut(paint).unwrap().surface_mut().unwrap().fill_rect(Rect::new(4, 4, 12, 12), &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    (s, paint, empty)
}

fn refused(s: &mut Session, id: &str, p: Value) {
    let st = s.active().unwrap();
    let (doc, steps, revision, journal) = (st.doc.clone(), st.history.past_len(), st.revision, s.journal.clone());
    let error = s.execute(id, p).unwrap_err().to_string();
    assert!(error.ends_with("Could not complete the Offset command because the selected area is empty."), "{error}");
    let st = s.active().unwrap();
    assert!(Arc::ptr_eq(&st.doc, &doc));
    assert_eq!((st.history.past_len(), st.revision), (steps, revision));
    assert_eq!(s.journal, journal);
}

#[test]
fn refusal_uses_the_target_layer_and_preserves_last_filter() {
    let (mut s, paint, empty) = layers();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1, "layer": paint.0})).unwrap();
    refused(&mut s, OFFSET, json!({"horizontal": 2}));
    assert_eq!(crate::filters::last_filter(&s).unwrap().0, "filter.blur.gaussianBlur");
    s.execute(OFFSET, json!({"horizontal": 2, "layer": paint.0})).unwrap();
    assert_eq!(crate::filters::last_filter(&s).unwrap().0, OFFSET);
    refused(&mut s, "filter.lastFilter", json!({}));
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({"layer": empty.0}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    refused(&mut s, OFFSET, json!({"layer": empty.0, "vertical": 1}));
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
}

#[test]
fn missing_layer_is_explained_without_dropping_the_float() {
    let (mut s, paint, _) = layers();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute(OFFSET, json!({"horizontal": 1})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let st = s.active().unwrap();
    let (doc, steps, journal) = (st.doc.clone(), st.history.past_len(), s.journal.clone());
    let missing = LayerId(u64::MAX);
    let expected = crate::commands::layer_listing(&doc);

    for (id, params) in [
        (OFFSET, json!({"layer": missing.0})),
        ("filter.other.minimum", json!({"layer": missing.0})),
        ("filter.lastFilter", json!({"layer": missing.0})),
        ("filter.lastFilter", json!({"layer": missing.0, "rasterize": true})),
    ] {
        let error = s.start(id, params).unwrap_err();
        assert!(matches!(&error, crate::EngineError::UnknownLayer { id, known } if *id == missing && *known == expected), "{id}: {error}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some());
        assert!(Arc::ptr_eq(&st.doc, &doc));
        assert_eq!(st.history.past_len(), steps);
        assert_eq!(s.journal, journal);
    }
}

#[test]
fn alternate_targets_on_an_empty_layer_still_accept_offset() {
    let (mut s, paint, _) = layers();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(OFFSET, json!({"horizontal": 1, "target": "mask"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Alpha 1"})).unwrap();
    s.execute(OFFSET, json!({"horizontal": 1, "target": {"channel": 0}})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute(OFFSET, json!({"horizontal": 1, "target": "quickMask"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(OFFSET, json!({"horizontal": 1})).unwrap();
}

#[test]
fn refusal_after_placing_a_piece_restores_the_float() {
    let (mut s, paint, _) = layers();
    s.execute("layer.select", json!({"layer": paint.0})).unwrap();
    s.execute(OFFSET, json!({"horizontal": 1})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    // Model a drop that couldn't store the piece. Before the drop the source still has paint.
    let mut erased = (*s.active().unwrap().doc).clone();
    let bounds = erased.bounds();
    erased.layer_mut(paint).unwrap().surface_mut().unwrap().fill_rect(bounds, &[0.0; 4]);
    let parts = crate::float_cmds::CutParts::new(&erased, paint, false, [1.0; 4], false).unwrap();
    s.active_mut().unwrap().floating.as_mut().unwrap().parts = Arc::new(crate::float_cmds::FloatingParts::Layer(Arc::new(parts)));
    for (id, params) in [(OFFSET, json!({"vertical": 1})), ("filter.lastFilter", json!({})), ("filter.lastFilter", json!({"rasterize": true}))] {
        refused(&mut s, id, params);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    }
}

#[test]
fn dialog_start_counts_paint_outside_the_canvas_but_not_erased_colour() {
    let (mut s, _, empty) = layers();
    for alpha in [0.0, 1.0] {
        s.edit("off canvas", |doc, _| {
            doc.layer_mut(empty).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 4, 28, 12), &[0.5, 0.2, 0.1, alpha]);
            Ok(())
        })
        .unwrap();
        let result = s.start(OFFSET, json!({"horizontal": 1}));
        if alpha == 0.0 {
            let error = result.expect_err("erased colour is empty");
            assert!(error.to_string().contains("Offset command"));
        } else {
            result.unwrap();
        }
    }
}
