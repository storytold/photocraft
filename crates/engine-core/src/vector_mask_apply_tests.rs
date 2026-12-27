//! Layer › Vector Mask › Apply (#31380): the vector mask, with its density and feather, goes into
//! the pixels in one step; a layer mask stays; groups, smart objects, adjustment layers, a disabled
//! vector mask and Lock All are refused.

use photocraft_doc::{Document, LayerId};
use serde_json::{Value, json};

use crate::Session;

const APPLY: &str = "layer.vectorMask.apply";

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// An 80 x 60 document (scaled down from the issue's 800 x 600) with a white Background and a
/// pixel layer filled from 10,10 to 40,40 whose vector mask is the rectangle 20,15 to 35,30.
fn setup(mode: &str, depth: u32) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("path.set", json!({"name": "fill", "path": {"subpaths": [{"knots": [[10, 10], [40, 10], [40, 40], [10, 40]]}]}})).unwrap();
    s.execute("path.fill", json!({"name": "fill", "color": "#c03020"})).unwrap();
    s.execute("path.set", json!({"path": {"subpaths": [{"knots": [[20, 15], [35, 15], [35, 30], [20, 30]]}]}})).unwrap();
    s.execute("layer.vectorMask.currentPath", json!({})).unwrap();
    (s, id)
}

fn worst(a: &Document, b: &Document) -> f32 {
    let (a, b) = (photocraft_compose::flatten(a), photocraft_compose::flatten(b));
    a.px.iter().zip(&b.px).flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs())).fold(0.0f32, f32::max)
}

#[test]
fn applying_keeps_the_composite_and_removes_the_vector_mask() {
    for mode in ["rgb", "cmyk", "grayscale"] {
        for depth in [8, 16, 32] {
            let what = format!("{mode} {depth}-bit");
            let (mut s, id) = setup(mode, depth);
            s.execute("layer.vectorMask.edit", json!({"density": 50, "feather": 10})).unwrap();
            let before = doc(&s).clone();
            let steps = s.active().unwrap().history.past_len();
            assert_eq!(s.execute(APPLY, json!({})).unwrap(), json!({"layer": id.0}), "{what}");
            let history = &s.active().unwrap().history;
            assert_eq!(history.past_len(), steps + 1, "{what}: one step");
            assert_eq!(history.undo_label(), Some("Apply Vector Mask"), "{what}");
            let layer = doc(&s).layer(id).unwrap();
            assert!(layer.vector_mask.is_none(), "{what}: the vector mask goes");
            assert!(layer.mask.is_none(), "{what}: no layer mask is added");
            // An integer layer stores the new alpha rounded to its depth.
            let tol = if depth == 8 { 1.5 / 255.0 } else { 1e-3 };
            let off = worst(&before, doc(&s));
            assert!(off <= tol, "{what}: the composite changed by {off}");
            // The pixels themselves now carry the mask: about half alpha away from the path (density
            // 50 %), more at its centre, which the 10 px feather keeps below full; none off the fill.
            let surf = layer.surface().unwrap();
            let alpha = surf.format().mode.color_channels();
            let a = |x, y| surf.sample_channel(x, y, alpha);
            let (far, centre) = (a(11, 39), a(27, 22));
            assert!((0.49..0.53).contains(&far), "{what}: {far}");
            assert!(centre > far + 0.05 && centre < 0.99, "{what}: {centre}");
            assert_eq!(a(50, 50), 0.0, "{what}");
            s.undo();
            assert_eq!(doc(&s), &before, "{what}: one Undo brings the mask and the pixels back");
        }
    }
}

#[test]
fn a_layer_mask_stays_with_its_density_and_feather() {
    for depth in [8, 16, 32] {
        let (mut s, id) = setup("rgb", depth);
        s.execute("select.rect", json!({"x": 5, "y": 5, "width": 28, "height": 30})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        s.execute("layer.layerMask.edit", json!({"density": 70, "feather": 4})).unwrap();
        s.execute("layer.vectorMask.edit", json!({"density": 50, "feather": 10})).unwrap();
        let before = doc(&s).clone();
        s.execute(APPLY, json!({})).unwrap();
        let layer = doc(&s).layer(id).unwrap();
        assert!(layer.vector_mask.is_none());
        assert_eq!(layer.mask, before.layer(id).unwrap().mask, "{depth}-bit: the layer mask is unchanged");
        let tol = if depth == 8 { 1.5 / 255.0 } else { 1e-3 };
        let off = worst(&before, doc(&s));
        assert!(off <= tol, "{depth}-bit: the composite changed by {off}");
    }
}

/// Every refusal leaves the document and its history as they were.
fn refused(s: &mut Session, params: Value, why: &str) {
    let before = s.active().map(|d| (d.doc.clone(), d.history.past_len()));
    let err = s.execute(APPLY, params).expect_err(why).to_string();
    assert!(err.contains(why), "{err:?} should say {why:?}");
    assert_eq!(s.active().map(|d| (d.doc.clone(), d.history.past_len())), before, "{why}: nothing changes");
}

#[test]
fn refused_for_a_disabled_vector_mask_lock_all_and_no_mask() {
    let (mut s, id) = setup("rgb", 8);
    s.execute("layer.vectorMask.enabled", json!({"enabled": false})).unwrap();
    refused(&mut s, json!({}), "disabled");
    s.execute("layer.vectorMask.enabled", json!({"enabled": true})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    refused(&mut s, json!({}), "locked");
    s.execute("layer.lockLayers", json!({"all": false})).unwrap();
    s.execute("layer.vectorMask.delete", json!({})).unwrap();
    refused(&mut s, json!({}), "no vector mask");
    // The Background has none either.
    let background = doc(&s).layers[0].id;
    assert_ne!(background, id);
    refused(&mut s, json!({"layer": background.0}), "no vector mask");
}

#[test]
fn refused_for_groups_smart_objects_and_adjustment_layers() {
    let kinds: [(&str, &str); 3] =
        [("layer.groupLayers", "Group"), ("layer.smartObjects.convertToSmartObject", "Smart Object"), ("layer.newAdjustmentLayer.invert", "Adjustment")];
    for (make, kind) in kinds {
        let (mut s, _) = setup("rgb", 8);
        s.execute("layer.vectorMask.delete", json!({})).unwrap();
        s.execute(make, json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.vectorMask.currentPath", json!({})).unwrap();
        assert!(doc(&s).layer(id).unwrap().vector_mask.is_some(), "{kind}");
        refused(&mut s, json!({}), &format!("{kind} layer"));
    }
}

#[test]
fn bad_params_and_no_document_are_errors() {
    let mut s = crate::session();
    assert!(s.execute(APPLY, json!({})).is_err(), "no document");
    let (mut s, _) = setup("rgb", 8);
    for params in [json!({"layer": 999_999}), json!({"layer": "nope"}), json!({"layer": -1}), json!({"layer": 1.5}), json!({"extra": true}), json!([1, 2])] {
        let before = (doc(&s).clone(), s.active().unwrap().history.past_len());
        assert!(s.execute(APPLY, params.clone()).is_err(), "{params}");
        assert_eq!((doc(&s).clone(), s.active().unwrap().history.past_len()), before, "{params}");
    }
}
