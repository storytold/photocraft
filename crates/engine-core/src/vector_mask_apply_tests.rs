//! Layer › Vector Mask › Apply (#31380): the vector mask, with its density and feather, goes into
//! the pixels in one step; a layer mask stays; groups, smart objects, adjustment layers, a disabled
//! vector mask and Lock All are refused.

use std::sync::Arc;

use photocraft_doc::{Document, LayerContent, LayerId};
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

/// A layer opaque through its default pixel, as KRA imports it: with no stored tiles, and with a
/// tile of other pixels. Apply masks every canvas pixel, so the composite stays the same.
#[test]
fn a_layer_opaque_through_its_default_pixel_is_masked() {
    for tile in [false, true] {
        let (mut s, id) = setup("rgb", 16);
        s.execute("layer.vectorMask.edit", json!({"density": 50, "feather": 4})).unwrap();
        let doc_mut = Arc::make_mut(s.active_mut().unwrap().doc_mut());
        let l = doc_mut.layer_mut(id).unwrap();
        let fmt = l.surface().unwrap().format();
        let mut surface = photocraft_raster::Surface::with_default(fmt, &[0.2, 0.4, 0.6, 1.0]);
        if tile {
            let r = photocraft_geom::Rect::new(5, 5, 15, 15);
            surface.write_region(r, &[0.9, 0.1, 0.1, 1.0].repeat(100));
        }
        l.content = LayerContent::Raster(surface);
        let before = doc(&s).clone();
        s.execute(APPLY, json!({})).unwrap();
        let layer = doc(&s).layer(id).unwrap();
        assert!(layer.vector_mask.is_none(), "tile {tile}");
        let off = worst(&before, doc(&s));
        assert!(off <= 1e-3, "tile {tile}: the composite changed by {off}");
        let surf = layer.surface().unwrap();
        // Far from the mask's path the default pixel's alpha is now the mask's outside value.
        assert!(surf.sample_channel(60, 50, 3) < 0.6, "tile {tile}");
        // Past the canvas the default pixel is masked too (the mask's outside value, as the vector
        // mask showed it): in the rest of a tile Apply wrote, and in a tile it never reached. Enlarging
        // the canvas or moving the layer must not show an opaque band.
        for (x, y) in [(200, 200), (-50, -50), (5000, 5000)] {
            let a = surf.sample_channel(x, y, 3);
            assert!((0.45..0.55).contains(&a), "tile {tile}: alpha {a} at {x},{y}");
        }
        s.undo();
        assert_eq!(doc(&s), &before, "tile {tile}");
    }
}

/// A shape layer's path is its vector mask but `vector_mask` is empty: it gets the kind's refusal.
#[test]
fn a_shape_layer_gets_the_kind_refusal() {
    let (mut s, _) = setup("rgb", 8);
    s.execute("shape.create", json!({"kind": "rect", "rect": [2, 2, 20, 20], "fill": "#000000"})).unwrap();
    refused(&mut s, json!({}), "Shape layer");
}

/// A refused Apply leaves a floating selection floating: no Move step, the piece where it was.
#[test]
fn a_refused_apply_leaves_a_floating_selection_floating() {
    let (mut s, _) = setup("rgb", 8);
    s.execute("layer.vectorMask.enabled", json!({"enabled": false})).unwrap();
    s.execute("select.rect", json!({"x": 12, "y": 12, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(APPLY, json!({})).unwrap_err().to_string();
    assert!(err.contains("disabled"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
}

/// Effects laid out from the pixels would change with the new alpha, so those layers are refused;
/// an effect that does not depend on it is no reason to refuse.
#[test]
fn refused_when_effects_would_move_with_the_new_alpha() {
    use photocraft_doc::{Effect, FxCommon, Gradient};
    let overlay = |align| Effect::GradientOverlay {
        common: FxCommon::new(photocraft_doc::BlendMode::Normal, 1.0),
        gradient: Gradient {
            stops: vec![(0.0, photocraft_color::Color::rgb(1.0, 0.0, 0.0)), (1.0, photocraft_color::Color::rgb(0.0, 0.0, 1.0))],
            align,
            ..Gradient::default()
        },
        dither: false,
        interpolation: None,
    };
    let stroke = Effect::ColorOverlay { common: FxCommon::new(photocraft_doc::BlendMode::Normal, 1.0), color: photocraft_color::Color::rgb(0.0, 1.0, 0.0) };
    let set = |s: &mut Session, id: LayerId, items: Vec<Effect>, hides: bool| {
        let l = Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap();
        l.effects.items = items;
        l.advanced.vector_mask_hides_effects = hides;
    };
    let (mut s, id) = setup("rgb", 8);
    set(&mut s, id, vec![overlay(true)], false);
    refused(&mut s, json!({}), "aligned Gradient Overlay");
    set(&mut s, id, vec![stroke.clone()], true);
    refused(&mut s, json!({}), "effects it hides");
    // Transparency Shapes Layer off: the mask is the effects' shape, whole-layer once it is gone.
    set(&mut s, id, vec![stroke.clone()], false);
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap().advanced.transparency_shapes = false;
    refused(&mut s, json!({}), "Transparency Shapes Layer off");
    // Off with nothing it would shape (no effects, no knockout) is no reason to refuse.
    set(&mut s, id, vec![], false);
    let before = doc(&s).clone();
    s.execute(APPLY, json!({})).unwrap();
    assert!(worst(&before, doc(&s)) <= 1.5 / 255.0);
    // Neither: an unaligned overlay, and effects that the mask does not hide.
    let (mut s, id) = setup("rgb", 8);
    set(&mut s, id, vec![overlay(false), stroke], false);
    s.execute(APPLY, json!({})).unwrap();
}

/// Pixels past the canvas edge do not change how the feather looks on the canvas: the coverage
/// there is the compositor's own, built over the canvas alone.
#[test]
fn off_canvas_pixels_leave_the_feather_on_the_canvas_alone() {
    let (mut s, id) = setup("rgb", 16);
    s.execute("layer.vectorMask.edit", json!({"feather": 5, "path": {"subpaths": [{"knots": [[0, 0], [80, 0], [80, 60], [0, 60]]}]}})).unwrap();
    let l = Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap();
    let fmt = l.surface().unwrap().format();
    let mut surface = photocraft_raster::Surface::new(fmt);
    surface.write_region(photocraft_geom::Rect::new(-20, 0, 60, 60), &[0.2, 0.4, 0.6, 1.0].repeat(80 * 60));
    l.content = LayerContent::Raster(surface);
    let before = doc(&s).clone();
    s.execute(APPLY, json!({})).unwrap();
    let off = worst(&before, doc(&s));
    assert!(off <= 1e-3, "the composite changed by {off}");
}

/// A pixel lock the layer is under, or its dense budget, refuses before a floating selection drops:
/// the call may name another layer than the one the piece floats on.
#[test]
fn an_apply_refused_by_a_pixel_lock_leaves_a_floating_selection_floating() {
    let (mut s, first) = setup("rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    let locked = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.vectorMask.currentPath", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    s.execute("select.rect", json!({"x": 12, "y": 12, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(APPLY, json!({"layer": locked.0})).unwrap_err().to_string();
    assert!(err.contains("locked"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
}

/// A generative layer is refused, and before a floating selection on another layer drops.
#[test]
fn a_generative_layer_is_refused_before_a_floating_selection_drops() {
    let (mut s, first) = setup("rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    let generative = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.vectorMask.currentPath", json!({})).unwrap();
    let l = Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(generative).unwrap();
    let shown = l.surface().unwrap().clone();
    l.generative = Some(Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown])));
    refused(&mut s, json!({"layer": generative.0}), "generative layer");
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    s.execute("select.rect", json!({"x": 12, "y": 12, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(APPLY, json!({"layer": generative.0})).unwrap_err().to_string();
    assert!(err.contains("generative layer"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
}

/// Only the displayed frame of a video layer would be baked, so it is refused.
#[test]
fn a_video_layer_is_refused() {
    let (mut s, id) = setup("rgb", 8);
    let l = Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap();
    let frame = l.surface().unwrap().clone();
    l.video = Some(photocraft_doc::VideoData::new(vec![frame.clone(), frame], 24.0));
    refused(&mut s, json!({}), "video layer");
}

/// The coverage is built over the canvas and the pixels, across the path's whole reach: a path far
/// larger than the pixels is refused by the budget, with the document unchanged.
#[test]
fn a_path_far_larger_than_the_pixels_is_refused_by_the_budget() {
    let (mut s, id) = setup("rgb", 8);
    s.execute("layer.vectorMask.edit", json!({"path": {"subpaths": [{"knots": [[0, 0], [100001, 0], [100001, 100001], [0, 100001]]}]}})).unwrap();
    let l = Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap();
    let fmt = l.surface().unwrap().format();
    let mut surface = photocraft_raster::Surface::new(fmt);
    surface.write_region(photocraft_geom::Rect::new(100_000, 100_000, 100_001, 100_001), &[1.0, 0.0, 0.0, 1.0]);
    l.content = LayerContent::Raster(surface);
    refused(&mut s, json!({}), "working memory");
}

/// A piece floated far away makes the layer's bounds too large for Apply: judged on the document as
/// the drop leaves it, so the refusal comes before the drop and the piece still floats.
#[test]
fn a_budget_refusal_after_the_drop_leaves_a_floating_selection_floating() {
    let (mut s, _) = setup("rgb", 8);
    s.execute("select.rect", json!({"x": 12, "y": 12, "width": 10, "height": 10})).unwrap();
    s.execute("select.float", json!({"copy": true, "dx": 100_000, "dy": 100_000})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let steps = s.active().unwrap().history.past_len();
    let err = s.execute(APPLY, json!({})).unwrap_err().to_string();
    assert!(err.contains("working memory"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no Move step");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
}

/// Past the canvas, the vector mask keeps covering a layer that is opaque through its default pixel:
/// the area it reaches is baked, not only the canvas, so enlarging the canvas shows no hole.
#[test]
fn a_mask_reaching_past_the_canvas_keeps_covering_a_default_opaque_layer() {
    let (mut s, id) = setup("rgb", 8);
    s.execute("layer.vectorMask.edit", json!({"path": {"subpaths": [{"knots": [[60, 10], [100, 10], [100, 40], [60, 40]]}]}})).unwrap();
    let l = Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap();
    let fmt = l.surface().unwrap().format();
    l.content = LayerContent::Raster(photocraft_raster::Surface::with_default(fmt, &[0.2, 0.4, 0.6, 1.0]));
    s.execute(APPLY, json!({})).unwrap();
    let surf = doc(&s).layer(id).unwrap().surface().unwrap();
    for (x, y, shown) in [(70, 20, true), (90, 20, true), (90, 50, false), (30, 20, false), (200, 20, false)] {
        let a = surf.sample_channel(x, y, 3);
        assert_eq!(a > 0.5, shown, "alpha {a} at {x},{y}");
    }
}
