//! #12849: the History Brush's Behind mode (`"mode":"behind"`, as the Pattern Stamp's) paints the
//! source state beneath the layer's pixels, so it shows only where the layer is transparent. The
//! live stroke shows what the commit paints. Without it, Normal, Darken and Lighten paint as before.

use serde_json::json;

use super::*;

const W: i32 = 48;
const H: i32 = 16;
const GREEN: [f32; 4] = [0.1, 0.7, 0.1, 1.0];
const BLUE: [f32; 4] = [0.1, 0.2, 0.8, 1.0];

/// A `depth` RGB document with a layer over the Background: all green (History row 2), then
/// blue on its left half and transparent on its right half (row 3, the current state).
fn half_filled(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "mode": "rgb"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    for half in [false, true] {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let data: Vec<f32> = (b.y0..b.y1)
                .flat_map(|y| (b.x0..b.x1).map(move |x| (x, y)))
                .flat_map(|(x, _)| {
                    photocraft_raster::from_rgba(
                        &fmt,
                        if !half {
                            GREEN
                        } else if x < W / 2 {
                            BLUE
                        } else {
                            [0.0; 4]
                        },
                    )
                })
                .collect();
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    }
    s
}

/// A stroke across the whole layer from History row 2 (all green).
fn stroke(mode: Option<&str>) -> Value {
    let mut p = json!({"points": [[0, 8], [W, 8]], "size": 40, "hardness": 100, "state": 2});
    if let Some(mode) = mode {
        p["mode"] = json!(mode);
    }
    p
}

fn layer_rgba(doc: &Document, s: &Session, x: i32, y: i32) -> [f32; 4] {
    doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 0.01)
}

#[test]
fn behind_paints_the_source_only_where_the_layer_is_transparent() {
    for depth in [8u64, 16, 32] {
        let mut s = half_filled(depth);
        let history = s.active().unwrap().history.past_len();
        s.execute("paint.historyBrush", stroke(Some("behind"))).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let (left, right) = (layer_rgba(&doc, &s, 8, 8), layer_rgba(&doc, &s, 40, 8));
        assert!(close(left, BLUE), "depth {depth}: the opaque half keeps its pixels: {left:?}");
        assert!(close(right, GREEN), "depth {depth}: the transparent half gets the source: {right:?}");
        assert_eq!(s.active().unwrap().history.past_len(), history + 1);
        // Any capitalisation, as the options bar sends "Behind".
        let mut s = half_filled(depth);
        s.execute("paint.historyBrush", stroke(Some("Behind"))).unwrap();
        let doc = s.active().unwrap().doc.clone();
        assert!(close(layer_rgba(&doc, &s, 8, 8), BLUE) && close(layer_rgba(&doc, &s, 40, 8), GREEN), "depth {depth}");
    }
}

#[test]
fn live_behind_stroke_shows_what_the_commit_paints() {
    let s = half_filled(8);
    let live = super::super::LiveRetouch::begin(&s, "paint.historyBrush", &stroke(Some("behind"))).unwrap();
    let (left, right) = (layer_rgba(&live.doc, &s, 8, 8), layer_rgba(&live.doc, &s, 40, 8));
    assert!(close(left, BLUE), "{left:?}");
    assert!(close(right, GREEN), "{right:?}");
}

#[test]
fn behind_on_the_background_changes_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "background": "#ffffff"})).unwrap();
    s.edit("red", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, W, H), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("paint.historyBrush", json!({"points": [[0, 8], [W, 8]], "size": 40, "hardness": 100, "state": 0, "mode": "behind"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    assert!(close(layer_rgba(&doc, &s, 24, 8), [1.0, 0.0, 0.0, 1.0]), "the Background has no transparency to paint behind");
}

#[test]
fn without_behind_normal_darken_and_lighten_paint_as_before() {
    let cases =
        [(None, GREEN, GREEN), (Some("normal"), GREEN, GREEN), (Some("darken"), [0.1, 0.2, 0.1, 1.0], GREEN), (Some("lighten"), [0.1, 0.7, 0.8, 1.0], GREEN)];
    for (mode, left_want, right_want) in cases {
        let mut s = half_filled(8);
        s.execute("paint.historyBrush", stroke(mode)).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let (left, right) = (layer_rgba(&doc, &s, 8, 8), layer_rgba(&doc, &s, 40, 8));
        assert!(close(left, left_want), "{mode:?}: {left:?}");
        assert!(close(right, right_want), "{mode:?}: {right:?}");
    }
}

#[test]
fn an_unknown_mode_is_an_error_and_changes_nothing() {
    for mode in ["clear", "behindd", ""] {
        let mut s = half_filled(8);
        let (doc, history) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        assert!(s.execute("paint.historyBrush", stroke(Some(mode))).is_err(), "{mode}");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn behind_is_refused_in_indexed_and_bitmap_documents() {
    for bitmap in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
        if bitmap {
            s.execute("image.mode.grayscale", json!({})).unwrap();
            s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
        } else {
            s.execute("image.mode.indexedColor", json!({})).unwrap();
        }
        let (doc, history) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let p = json!({"points": [[0, 8], [W, 8]], "size": 40, "hardness": 100, "state": 0, "mode": "behind"});
        let err = s.execute("paint.historyBrush", p.clone()).unwrap_err().to_string();
        assert!(err.contains("Behind is unavailable"), "bitmap {bitmap}: {err}");
        assert!(super::super::LiveRetouch::begin(&s, "paint.historyBrush", &p).is_err(), "bitmap {bitmap}: the live stroke too");
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
}
