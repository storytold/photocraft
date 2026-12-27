//! #13506: Outline Fill fills the enclosed area on the target in one history step, without
//! touching the selection; the selection clips it, Transparency lock and `erase` hold, and an
//! outline that fills nothing adds no state. Stroke, Feather and New Layer shape what it paints.

use super::*;

/// The upper-left half of a 20x20 canvas: (4, 4) is inside, (16, 16) outside.
const TRIANGLE: [[f32; 2]; 3] = [[2.0, 2.0], [18.0, 2.0], [2.0, 18.0]];

#[test]
fn fills_inside_the_outline_only_as_one_step() {
    let mut s = white();
    let before = past(&s);
    let r = s.execute("paint.outlineFill", fill(json!({}))).unwrap();
    assert_eq!(r["filled"], true, "{r}");
    assert!(red(&px(&s, 4, 4)), "inside is filled: {:?}", px(&s, 4, 4));
    assert!(white_px(&px(&s, 16, 16)), "outside is untouched: {:?}", px(&s, 16, 16));
    assert_eq!(past(&s), before + 1, "one history state");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Outline Fill"));
    assert!(s.active().unwrap().doc.selection.is_none(), "no selection is made");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(white_px(&px(&s, 4, 4)), "undo restores the pixels");
}

/// As the Lasso selects it (#33243): sharp and feathered fills are rasterised apart.
#[test]
fn an_outline_twice_round_leaves_no_hole() {
    let twice = [[1, 1], [19, 1], [19, 19], [1, 19], [1, 1], [5, 5], [15, 5], [15, 15], [5, 15], [5, 5]];
    for feather in [0.0, 0.5] {
        let mut s = white();
        s.execute("paint.outlineFill", fill(json!({"points": twice, "feather": feather}))).unwrap();
        assert!(red(&px(&s, 10, 10)), "feather {feather}: the twice-wound middle: {:?}", px(&s, 10, 10));
        assert!(red(&px(&s, 3, 3)), "feather {feather}: the once-wound ring: {:?}", px(&s, 3, 3));
    }
}

#[test]
fn the_selection_clips_the_fill_and_stays_as_it_was() {
    let mut s = white();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 6, "height": 20, "antiAlias": false})).unwrap();
    let selection = s.active().unwrap().doc.selection.clone();
    s.execute("paint.outlineFill", fill(json!({}))).unwrap();
    assert!(red(&px(&s, 4, 4)), "inside both is filled");
    assert!(white_px(&px(&s, 10, 4)), "inside the outline but outside the selection is untouched");
    assert!(s.active().unwrap().doc.selection == selection, "the selection is unchanged");
}

#[test]
fn erase_clears_the_enclosed_area_to_transparency() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("paint.outlineFill", fill(json!({"erase": true}))).unwrap();
    assert!(px(&s, 4, 4)[3] < 0.01, "inside is cleared: {:?}", px(&s, 4, 4));
    assert!(px(&s, 16, 16)[3] > 0.99, "outside keeps its paint: {:?}", px(&s, 16, 16));
}

#[test]
fn transparency_lock_keeps_empty_pixels_empty() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 6, "height": 20, "antiAlias": false})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    s.execute("paint.outlineFill", fill(json!({}))).unwrap();
    assert!(red(&px(&s, 4, 4)), "painted pixels take the fill");
    assert!(px(&s, 10, 4)[3] < 0.01, "transparent pixels stay transparent: {:?}", px(&s, 10, 4));
}

#[test]
fn an_outline_over_a_huge_sparse_canvas_is_refused_before_rasterizing() {
    // A transparent canvas stores no tiles, so only the outline's dense masks could exhaust memory: an
    // outline over the whole canvas needs more than the dense budget for its coverage and mask alone.
    const WIDTH: u32 = 32768;
    let height = (crate::allocation::MAX_DENSE_BYTES / (5 * u64::from(WIDTH))) as u32 + 1;
    let mut s = crate::session();
    s.execute("file.new", json!({"width": WIDTH, "height": height, "background": "transparent"})).unwrap();
    let before = past(&s);
    let doc = s.active().unwrap().doc.clone();
    let (w, h) = (f64::from(WIDTH), f64::from(height));
    let corners = json!([[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]);
    for extra in [json!({}), json!({"style": "fillStroke", "feather": 4}), json!({"source": "average", "sampleLayer": "all"})] {
        let mut params = json!({"points": corners, "color": "#ff0000", "antiAlias": false});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let err = s.execute("paint.outlineFill", params).unwrap_err().to_string();
        assert!(err.contains("Outline Fill would need") && err.contains("working memory"), "{err}");
        assert_eq!(past(&s), before, "no history step");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc), "the document is unchanged");
    }
}

#[test]
fn outline_working_memory_counts_every_buffer_held_at_once() {
    assert_eq!(outline_bytes_per_px(true, false, false, false, false, false), 5, "coverage and the fill's mask");
    assert_eq!(outline_bytes_per_px(true, true, true, false, false, false), 4 + 2 + 12 + 8);
    assert_eq!(outline_bytes_per_px(true, true, false, true, true, true), 4 + 2 + 12 + 5 + 2 + 32);
}

#[test]
fn behind_on_opaque_pixels_preserves_redo() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let before = past(&s);
    let blue = px(&s, 4, 4);
    assert!(s.active().unwrap().history.can_redo());
    assert_eq!(s.execute("paint.outlineFill", fill(json!({"mode": "behind"}))).unwrap()["filled"], false);
    assert_eq!(past(&s), before);
    assert_eq!(px(&s, 4, 4), blue);
    s.execute("edit.redo", json!({})).unwrap();
    assert!(px(&s, 4, 4)[1] > 0.99);
}

#[test]
fn behind_on_a_transparent_layer_still_fills_and_records_history() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = past(&s);
    assert_eq!(s.execute("paint.outlineFill", fill(json!({"mode": "behind"}))).unwrap()["filled"], true);
    assert!(red(&px(&s, 4, 4)));
    assert_eq!(past(&s), before + 1);
}

#[test]
fn behind_with_new_layer_paints_the_new_layer_and_leaves_the_background() {
    let mut s = white();
    let background = s.active().unwrap().active_layer.unwrap();
    let before = past(&s);
    let r = s.execute("paint.outlineFill", fill(json!({"mode": "behind", "newLayer": true}))).unwrap();
    assert_eq!(r["filled"], true, "{r}");
    assert!(red(&px(&s, 4, 4)), "the new layer takes the fill: {:?}", px(&s, 4, 4));
    let bg = s.active().unwrap().doc.layer(background).unwrap().surface().unwrap().pixel(4, 4);
    assert!(white_px(&bg), "the Background is untouched: {bg:?}");
    assert_eq!(past(&s), before + 1, "one history state");
}

#[test]
fn behind_with_a_transparent_colour_changes_nothing_and_keeps_redo() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let before = past(&s);
    assert!(s.active().unwrap().history.can_redo());
    let r = s.execute("paint.outlineFill", fill(json!({"mode": "behind", "color": "#ff000000"}))).unwrap();
    assert_eq!(r["filled"], false, "{r}");
    assert_eq!(past(&s), before, "no state");
    assert!(s.active().unwrap().history.can_redo(), "the redo step is kept");
    assert!(px(&s, 4, 4)[3] < 0.01, "nothing is painted: {:?}", px(&s, 4, 4));
}

#[test]
fn behind_over_opaque_and_clear_pixels_is_one_undo_step() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 20, "antiAlias": false})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let before = past(&s);
    let r = s.execute("paint.outlineFill", fill(json!({"mode": "behind"}))).unwrap();
    assert_eq!(r["filled"], true, "{r}");
    assert_eq!(past(&s), before + 1, "one history state");
    assert!(red(&px(&s, 15, 3)), "a clear pixel takes the fill: {:?}", px(&s, 15, 3));
    let blue = px(&s, 4, 4);
    assert!(blue[2] > 0.99 && blue[0] < 0.01, "an opaque pixel keeps its colour: {blue:?}");
    s.execute("edit.undo", json!({})).unwrap();
    assert!(px(&s, 15, 3)[3] < 0.01, "one Undo restores the clear pixel");
    assert!(px(&s, 4, 4)[2] > 0.99, "and keeps the opaque one");
}

#[test]
fn indexed_stroke_and_fill_with_stroke_are_refused_too() {
    let mut s = white();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    let before = past(&s);
    let doc = s.active().unwrap().doc.clone();
    for extra in [json!({"style": "stroke"}), json!({"style": "fillStroke"}), json!({"erase": true})] {
        let err = s.execute("paint.outlineFill", fill(extra.clone())).unwrap_err();
        assert!(err.to_string().contains("Indexed Color"), "{extra}: {err}");
    }
    assert_eq!(past(&s), before);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc), "no pixel leaves the palette");
}

#[test]
fn indexed_pixel_fill_does_not_mutate_the_document() {
    let mut s = white();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    let before = past(&s);
    let doc = s.active().unwrap().doc.clone();
    let err = s.execute("paint.outlineFill", fill(json!({}))).unwrap_err();
    assert!(err.to_string().contains("Indexed Color"));
    assert_eq!(past(&s), before);
    assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
}

#[test]
fn outline_does_not_add_layers_in_nonlayered_color_modes() {
    for (mode, convert, label) in [("rgb", "image.mode.indexedColor", "Indexed Color"), ("cmyk", "image.mode.multichannel", "Multichannel")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20, "mode": mode, "background": "white"})).unwrap();
        s.execute(convert, json!({})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let before = past(&s);
        let err = s.execute("paint.outlineFill", fill(json!({"newLayer": true}))).unwrap_err();
        assert!(err.to_string().contains(label), "{err}");
        assert_eq!(past(&s), before);
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
    }
}

#[test]
fn dissolve_paints_each_pixel_whole_at_full_strength() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    let r = s.execute("paint.outlineFill", fill(json!({"mode": "dissolve", "opacity": 50}))).unwrap();
    assert_eq!(r["filled"], true, "{r}");
    let (mut inner_painted, mut inner_clear) = (0, 0);
    for y in 0..20 {
        for x in 0..20 {
            let a = px(&s, x, y)[3];
            assert!(a < 0.01 || a > 0.99, "({x}, {y}) is painted whole or not at all: {a}");
            if x >= 3 && y >= 3 && x + y <= 15 {
                if a > 0.99 { inner_painted += 1 } else { inner_clear += 1 }
            }
        }
    }
    assert!(inner_painted > 0 && inner_clear > 0, "the dissolve takes some of the outline's interior: {inner_painted} painted, {inner_clear} clear");
    assert!(px(&s, 16, 16)[3] < 0.01, "outside the outline stays clear");
}

#[test]
fn dissolve_strokes_are_whole_pixels_too() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    let r = s.execute("paint.outlineFill", fill(json!({"mode": "dissolve", "opacity": 50, "style": "stroke", "strokeWidth": 4}))).unwrap();
    assert_eq!(r["filled"], true, "{r}");
    let mut painted = 0;
    for y in 0..20 {
        for x in 0..20 {
            let a = px(&s, x, y)[3];
            assert!(a < 0.01 || a > 0.99, "({x}, {y}) is painted whole or not at all: {a}");
            if a > 0.99 {
                painted += 1;
            }
        }
    }
    assert!(painted > 0, "the stroke paints some pixels");
}

#[test]
fn an_outline_with_too_many_edges_is_refused_before_it_is_rasterized() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 6000, "background": "white"})).unwrap();
    let before = past(&s);
    // Twenty thousand edges, each 6,000 rows tall: far past the edge-sample limit the Lasso also uses.
    let points: Vec<[f32; 2]> = (0..20_000).map(|i| if i % 2 == 0 { [1.0, 0.0] } else { [18.0, 6000.0] }).collect();
    let err = s.execute("paint.outlineFill", json!({"points": points})).unwrap_err();
    assert!(err.to_string().contains("too many edges"), "{err}");
    assert_eq!(past(&s), before, "no state");
}

/// The whole 20x20 canvas.
const SQUARE: [[f32; 2]; 4] = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];

mod average {
    use super::*;

    fn close(p: &[f32], want: [f32; 3]) -> bool {
        p[..3].iter().zip(want).all(|(a, b)| (a - b).abs() < 0.02)
    }

    #[test]
    fn fills_with_the_mean_colour_inside_the_outline() {
        let mut s = white();
        // Left half red, right half yellow: their average is orange.
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 20, "antiAlias": false})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        s.execute("select.inverse", json!({})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ffff00"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let before = past(&s);
        let r = s.execute("paint.outlineFill", json!({"points": SQUARE, "source": "average", "antiAlias": false})).unwrap();
        assert_eq!(r["filled"], true, "{r}");
        for (x, y) in [(2, 2), (17, 17)] {
            assert!(close(&px(&s, x, y), [1.0, 0.5, 0.0]), "({x}, {y}) is orange: {:?}", px(&s, x, y));
        }
        assert_eq!(past(&s), before + 1, "one history state");
    }

    #[test]
    fn transparent_pixels_do_not_count() {
        let mut s = white();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 20, "antiAlias": false})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("paint.outlineFill", json!({"points": SQUARE, "source": "average", "antiAlias": false})).unwrap();
        assert!(close(&px(&s, 15, 15), [0.0, 0.0, 1.0]), "only the blue counts: {:?}", px(&s, 15, 15));
        assert!(px(&s, 15, 15)[3] > 0.99, "the fill is opaque");
    }

    #[test]
    fn an_empty_layer_is_refused_unless_all_layers_are_sampled() {
        let mut s = white();
        s.execute("layer.new.layer", json!({})).unwrap();
        let before = past(&s);
        let r = s.execute("paint.outlineFill", json!({"points": TRIANGLE, "source": "average"}));
        assert!(r.is_err(), "nothing to average on an empty layer: {r:?}");
        assert_eq!(past(&s), before, "no state");
        let all = json!({"points": TRIANGLE, "source": "average", "sampleLayer": "all", "antiAlias": false});
        s.execute("paint.outlineFill", all).unwrap();
        assert!(white_px(&px(&s, 4, 4)) && px(&s, 4, 4)[3] > 0.99, "All Layers averages the white below: {:?}", px(&s, 4, 4));
    }

    #[test]
    fn one_opaque_pixel_in_a_large_outline_is_enough() {
        // Its weight rounds the 8-bit mean alpha to 0; it still counts.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
        s.execute("select.rect", json!({"x": 50, "y": 50, "width": 1, "height": 1, "antiAlias": false})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let whole = json!({"points": [[0, 0], [100, 0], [100, 100], [0, 100]], "source": "average", "antiAlias": false});
        s.execute("paint.outlineFill", whole).unwrap();
        assert!(close(&px(&s, 10, 10), [0.0, 0.0, 1.0]) && px(&s, 10, 10)[3] > 0.99, "{:?}", px(&s, 10, 10));
    }

    #[test]
    fn an_unknown_source_is_refused() {
        let mut s = white();
        for source in [json!("pattern"), json!(3)] {
            let r = s.execute("paint.outlineFill", fill(json!({"source": source})));
            assert!(r.is_err(), "{source} is refused: {r:?}");
        }
    }
}

/// A 10x10 square in the middle of the canvas: pixels 5..15 on each axis.
const BOX: [[f32; 2]; 4] = [[5.0, 5.0], [15.0, 5.0], [15.0, 15.0], [5.0, 15.0]];

/// Average colours the fill only: a stroke alone takes the foreground, and an empty layer inside the outline is not refused.
#[test]
fn a_stroke_alone_takes_the_foreground_not_the_average() {
    let mut s = white();
    s.execute("layer.new.layer", json!({})).unwrap();
    let r = s
        .execute(
            "paint.outlineFill",
            json!({"points": BOX, "color": "#ff0000", "antiAlias": false, "source": "average", "style": "stroke", "strokeWidth": 2, "strokeLocation": "outside"}),
        )
        .unwrap();
    assert_eq!(r["filled"], true, "{r}");
    assert!(red(&px(&s, 4, 10)), "the stroke is the foreground: {:?}", px(&s, 4, 10));
    assert!(px(&s, 10, 10)[3] < 0.01, "the inside is not filled: {:?}", px(&s, 10, 10));
}

/// Stroke, Fill & Stroke, Feather and New Layer.
mod stroke_feather_layer {
    use super::*;

    fn boxed(extra: Value) -> Value {
        let mut p = json!({"points": BOX, "color": "#ff0000", "antiAlias": false});
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        p
    }

    /// Which of the pixels x = 2..=8 on row 10 the stroke painted red.
    fn red_row(s: &Session) -> Vec<i32> {
        (2..=8).filter(|&x| red(&px(s, x, 10))).collect()
    }

    #[test]
    fn stroke_paints_a_band_inside_centred_on_or_outside_the_outline() {
        for (location, want) in [("inside", vec![5, 6]), ("center", vec![4, 5]), ("outside", vec![3, 4])] {
            let mut s = white();
            s.execute("paint.outlineFill", boxed(json!({"style": "stroke", "strokeWidth": 2, "strokeLocation": location}))).unwrap();
            assert_eq!(red_row(&s), want, "{location}");
            assert!(white_px(&px(&s, 10, 10)), "{location}: the middle is not filled");
        }
    }

    #[test]
    fn fill_and_stroke_strokes_with_the_background_colour_in_one_step() {
        let mut s = white();
        s.tools.background = [0.0, 0.0, 1.0, 1.0];
        let before = past(&s);
        s.execute("paint.outlineFill", boxed(json!({"style": "fillStroke", "strokeWidth": 1, "strokeLocation": "inside"}))).unwrap();
        assert!(red(&px(&s, 10, 10)), "the middle takes the fill: {:?}", px(&s, 10, 10));
        let edge = px(&s, 5, 10);
        assert!(edge[2] > 0.99 && edge[0] < 0.01, "the edge takes the background: {edge:?}");
        assert_eq!(past(&s), before + 1, "one history state");
        let r = s.execute("paint.outlineFill", boxed(json!({"style": "fillStroke", "strokeColor": "#00ff00"}))).unwrap();
        assert_eq!(r["filled"], true);
        assert!(px(&s, 5, 10)[1] > 0.99, "an explicit stroke colour wins: {:?}", px(&s, 5, 10));
    }

    #[test]
    fn behind_with_a_transparent_fill_still_strokes_an_opaque_outline() {
        let mut s = white();
        s.execute("layer.new.layer", json!({})).unwrap();
        let before = past(&s);
        let r = s
            .execute(
                "paint.outlineFill",
                boxed(json!({"mode": "behind", "color": "#ff000000", "style": "fillStroke", "strokeColor": "#00ff00", "strokeWidth": 1, "strokeLocation": "inside"})),
            )
            .unwrap();
        assert_eq!(r["filled"], true, "{r}");
        assert_eq!(past(&s), before + 1, "one history state");
        let edge = px(&s, 5, 10);
        assert!(edge[1] > 0.99 && edge[0] < 0.01 && edge[2] < 0.01, "the opaque stroke paints: {edge:?}");
        assert!(px(&s, 10, 10)[3] < 0.01, "the transparent fill paints nothing: {:?}", px(&s, 10, 10));
    }

    #[test]
    fn the_stroke_follows_the_outline_not_the_canvas_edge() {
        let mut s = white();
        let before = past(&s);
        let outside = json!({"points": SQUARE, "color": "#ff0000", "antiAlias": false, "style": "stroke", "strokeLocation": "outside"});
        assert_eq!(s.execute("paint.outlineFill", outside).unwrap()["filled"], false, "an outside stroke of the whole canvas lies off it");
        assert_eq!(past(&s), before);
        let inside = json!({"points": SQUARE, "color": "#ff0000", "antiAlias": false, "style": "stroke", "strokeLocation": "inside", "strokeWidth": 1});
        s.execute("paint.outlineFill", inside).unwrap();
        assert!(red(&px(&s, 0, 10)) && white_px(&px(&s, 1, 10)), "inside it frames the canvas");
    }

    #[test]
    fn feather_softens_the_edge_and_keeps_the_middle() {
        let mut s = white();
        s.execute("paint.outlineFill", boxed(json!({"feather": 2}))).unwrap();
        assert!(px(&s, 10, 10)[1] < 0.05, "the middle is fully filled: {:?}", px(&s, 10, 10));
        let edge = px(&s, 5, 10)[1];
        assert!(edge > 0.2 && edge < 0.8, "the edge is half filled: {edge}");
        assert!(px(&s, 3, 10)[1] < 0.99, "the fill spreads past the outline: {:?}", px(&s, 3, 10));
        assert!(px(&s, 0, 10)[1] > 0.97, "and fades out: {:?}", px(&s, 0, 10));
    }

    #[test]
    fn new_layer_paints_a_new_active_layer_above_in_one_step() {
        let mut s = white();
        let below = s.active().unwrap().active_layer.unwrap();
        let layers = s.active().unwrap().doc.walk().len();
        let before = past(&s);
        let r = s.execute("paint.outlineFill", boxed(json!({"newLayer": true}))).unwrap();
        let made = s.active().unwrap().active_layer.unwrap();
        assert_eq!(r["layer"], made.0, "{r}");
        assert_ne!(made, below, "the new layer is active");
        assert_eq!(s.active().unwrap().doc.walk().len(), layers + 1);
        assert!(red(&px(&s, 10, 10)) && px(&s, 2, 2)[3] < 0.01, "only the outline is painted on it");
        let bg = s.active().unwrap().doc.layer(below).unwrap().surface().unwrap().pixel(10, 10);
        assert!(white_px(&bg), "the layer below is untouched: {bg:?}");
        assert_eq!(past(&s), before + 1, "one history state");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.walk().len(), layers, "undo removes the layer");
        assert_eq!(s.active().unwrap().active_layer, Some(below));
    }

    #[test]
    fn average_on_a_new_layer_reads_the_layer_it_was_drawn_on() {
        let mut s = white();
        s.execute("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
        s.execute("paint.outlineFill", json!({"points": BOX, "antiAlias": false, "source": "average", "newLayer": true})).unwrap();
        assert!(px(&s, 10, 10)[1] > 0.99 && px(&s, 10, 10)[0] < 0.01, "green from below: {:?}", px(&s, 10, 10));
    }

    #[test]
    fn a_hidden_target_is_refused_in_place_but_not_for_a_new_layer() {
        let mut s = white();
        s.execute("layer.hideLayers", json!({})).unwrap();
        let before = past(&s);
        let r = s.execute("paint.outlineFill", boxed(json!({})));
        assert!(r.is_err_and(|e| e.to_string().contains(crate::hidden_target::HIDDEN)), "in place is refused");
        assert_eq!(past(&s), before);
        let r = s.execute("paint.outlineFill", boxed(json!({"newLayer": true}))).unwrap();
        assert_eq!(r["filled"], true, "{r}");
        assert!(red(&px(&s, 10, 10)), "the new layer is painted");
        assert_eq!(past(&s), before + 1);
    }

    #[test]
    fn a_type_layer_takes_a_new_layer_above_but_is_not_filled_in_place() {
        let mut s = white();
        s.execute("type.create", json!({"x": 2, "y": 15, "text": "Hi", "size": 12, "color": "#000000"})).unwrap();
        let before = past(&s);
        assert!(s.execute("paint.outlineFill", boxed(json!({}))).is_err(), "a type layer is not painted in place");
        assert_eq!(past(&s), before);
        let r = s.execute("paint.outlineFill", boxed(json!({"newLayer": true}))).unwrap();
        assert_eq!(r["filled"], true, "{r}");
        assert!(red(&px(&s, 10, 10)), "the new layer is painted");
        assert_eq!(past(&s), before + 1);
    }

    #[test]
    fn bad_values_are_refused_without_a_state() {
        let mut s = white();
        let before = past(&s);
        for extra in [
            json!({"style": "outline"}),
            json!({"style": "stroke", "strokeLocation": "middle"}),
            json!({"feather": "soft"}),
            json!({"erase": true, "newLayer": true}),
        ] {
            let r = s.execute("paint.outlineFill", boxed(extra.clone()));
            assert!(r.is_err(), "{extra} is refused: {r:?}");
        }
        assert_eq!(past(&s), before);
    }
}

mod fills_nothing {
    use super::*;

    #[test]
    fn an_outline_off_the_canvas_adds_no_state() {
        let mut s = white();
        let before = past(&s);
        let off = json!({"points": [[-30, -30], [-10, -30], [-30, -10]], "color": "#ff0000"});
        assert_eq!(s.execute("paint.outlineFill", off).unwrap()["filled"], false);
        assert_eq!(past(&s), before);
    }

    #[test]
    fn an_outline_outside_the_selection_adds_no_state() {
        let mut s = white();
        s.execute("select.rect", json!({"x": 14, "y": 14, "width": 6, "height": 6, "antiAlias": false})).unwrap();
        let before = past(&s);
        assert_eq!(s.execute("paint.outlineFill", fill(json!({}))).unwrap()["filled"], false);
        assert_eq!(past(&s), before);
        assert!(white_px(&px(&s, 4, 4)));
    }

    #[test]
    fn too_few_or_bad_points_are_refused_without_a_state() {
        let mut s = white();
        let before = past(&s);
        let malformed = [json!([[1, 1], [5, 5], [9, 1], null]), json!([[1, 1], [5, 5], [9, 1], [2, 2, 2]]), json!([[1, 1], [5, 5], [9, 1], ["3", 3]])];
        for points in [json!([]), json!([[1, 1], [5, 5]]), json!([[1, 1], [5, 5], [null, 3]]), json!("nope")].into_iter().chain(malformed) {
            let r = s.execute("paint.outlineFill", json!({"points": points}));
            assert!(r.is_err(), "{points} is refused: {r:?}");
        }
        // A huge but finite point still fills the canvas part and doesn't wrap or panic.
        let huge = json!({"points": [[1.0, 1.0], [5.0, 5.0], [1.0, 1e30]], "color": "#ff0000"});
        assert!(s.execute("paint.outlineFill", huge).is_ok());
        assert_eq!(past(&s), before + 1);
    }
}

#[test]
fn clear_is_refused_on_a_channel_without_a_state() {
    let mut s = white();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    let before = past(&s);
    let r = s.execute("paint.outlineFill", fill(json!({"erase": true, "target": {"channel": 0}})));
    assert!(r.is_err_and(|e| e.to_string().contains(OUTLINE_CLEAR_REFUSAL)), "Clear has no transparency to erase to");
    let r = s.execute("paint.outlineFill", fill(json!({"mode": "clear", "target": "quickMask"})));
    assert!(r.is_err(), "nor does the Quick Mask");
    assert_eq!(past(&s), before);
}

/// The `path` form (#33437) takes only what it uses, and an empty result adds no state.
#[test]
fn a_path_refuses_what_it_does_not_take_and_adds_no_state_for_nothing() {
    let mut s = white();
    let before = past(&s);
    let path = json!({"subpaths": [{"knots": TRIANGLE}]});
    for extra in [json!({"points": TRIANGLE}), json!({"erase": true}), json!({"historyName": "Brush Tool"})] {
        let mut p = extra.clone();
        p["path"] = path.clone();
        assert!(s.execute("paint.outlineFill", p).is_err(), "{extra}");
    }
    let off = json!({"subpaths": [{"knots": [[30, 30], [40, 30], [30, 40]]}]});
    assert_eq!(s.execute("paint.outlineFill", json!({"path": off})).unwrap()["filled"], false);
    assert_eq!(past(&s), before);
    assert_eq!(s.execute("paint.outlineFill", json!({"path": path, "color": "#ff0000"})).unwrap()["filled"], true);
    assert!(red(&px(&s, 4, 4)) && white_px(&px(&s, 16, 16)));
}

/// A `path` the fill refuses is refused as the command is admitted, before a moved floating selection drops: the piece
/// still floats and no Move step is added.
#[test]
fn a_refused_path_fill_leaves_a_floating_selection_floating() {
    let mut s = white();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    let steps = past(&s);
    let path = json!({"subpaths": [{"knots": TRIANGLE}]});
    let refused = [
        json!({"path": path, "historyName": "Brush Tool"}),
        json!({"path": path, "erase": true}),
        json!({"path": {"subpaths": [{"knots": [[1e9, 0], [5, 5], [0, 5]]}]}}),
        // A target that does not exist: no Quick Mask is made, and the document has no alpha channel.
        json!({"path": path, "target": "quickMask"}),
        json!({"path": path, "target": {"channel": 3}}),
        // A layer mask the layer does not have, and a filter mask a pixel layer cannot have.
        json!({"path": path, "target": "mask"}),
        json!({"path": path, "target": "filterMask"}),
        // The points form takes no `historyName`, with `path` absent or null.
        json!({"points": TRIANGLE, "historyName": "Ellipse Tool"}),
        json!({"points": TRIANGLE, "historyName": "Ellipse Tool", "path": null}),
    ];
    for p in refused {
        assert!(s.execute("paint.outlineFill", p.clone()).is_err(), "{p}");
        assert!(s.active().unwrap().floating.is_some(), "the piece still floats: {p}");
        assert_eq!(past(&s), steps, "no Move step: {p}");
    }
    s.execute("paint.outlineFill", json!({"path": path, "color": "#ff0000"})).unwrap();
    assert_eq!(past(&s), steps + 2, "the Move, then the fill");
}

fn white() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
    s
}

/// The triangle in red, without anti-aliasing, plus `extra` params.
fn fill(extra: Value) -> Value {
    let mut p = json!({"points": TRIANGLE, "color": "#ff0000", "antiAlias": false});
    if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    p
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn px(s: &Session, x: i32, y: i32) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)
}

fn red(p: &[f32]) -> bool {
    p[0] > 0.99 && p[1] < 0.01 && p[2] < 0.01
}

fn white_px(p: &[f32]) -> bool {
    p[..3].iter().all(|&v| v > 0.99)
}
