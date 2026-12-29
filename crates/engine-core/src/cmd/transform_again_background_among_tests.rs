//! #28318: Transform Again with the Background among the selected layers, or linked to one, turns it
//! into a normal layer and transforms them all.

use photocraft_color::PixelFormat;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const AGAIN: &str = "edit.transform.again";
const HALVED_CANVAS: Rect = Rect { x0: 100, y0: 100, x1: 600, y1: 450 };
const HALVED_A: Rect = Rect { x0: 175, y0: 175, x1: 225, y1: 225 };

/// A 1000 x 700 white Background and a layer A, already scaled by half about its centre 200,200 to
/// 150,150-250,250. `last` is that scale. Returns the Background and A; A is selected.
fn scaled_by(last: Value) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.background().unwrap().id;
    let a = LayerId(s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(a).unwrap().surface_mut().unwrap().fill_rect(Rect::new(100, 100, 300, 300), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("edit.transform", last).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(150, 150, 250, 250));
    (s, bg, a)
}

/// The scale as the box commits it.
fn box_scale() -> Value {
    json!({"rect": [100, 100, 300, 300], "quad": [[150, 150], [250, 150], [250, 250], [150, 250]], "interpolation": "nearest"})
}

/// The same scale as a matrix.
fn matrix_scale() -> Value {
    json!({"matrix": [0.5, 0, 0, 0.5, 100, 100], "interpolation": "nearest"})
}

fn select_both(s: &mut Session, bg: LayerId) {
    s.execute("layer.select", json!({"layer": bg.0, "mode": "add"})).unwrap();
}

fn link_to(s: &mut Session, bg: LayerId, a: LayerId) {
    select_both(s, bg);
    s.execute("layer.linkLayers", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

/// Runs Again and checks the measured result, then that one Undo takes it all back.
fn again_halves_both(s: &mut Session, bg: LayerId, a: LayerId, case: &str) {
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute(AGAIN, json!({})).unwrap_or_else(|e| panic!("{case}: {e}"));
    let st = s.active().unwrap();
    assert!(st.doc.background().is_none(), "{case}: still a Background");
    assert_eq!(st.doc.layer(bg).unwrap().name, "Layer 0", "{case}");
    assert_eq!((bounds(s, bg), bounds(s, a)), (HALVED_CANVAS, HALVED_A), "{case}");
    let left = st.doc.layer(bg).unwrap().surface().unwrap();
    assert_eq!(left.sample_channel(50, 50, 3), 0.0, "{case}: what it no longer covers is transparent");
    assert!(st.doc.selection.is_none(), "{case}: the selection is gone");
    assert_eq!(st.history.past_len(), steps + 1, "{case}");
    assert_eq!(st.history.undo_label(), Some("Transform Again"), "{case}");
    s.undo();
    assert!(s.active().unwrap().doc == before, "{case}: one Undo brings everything back");
    assert!(s.active().unwrap().doc.is_background(bg), "{case}");
}

#[test]
fn again_takes_a_selected_or_linked_background_along() {
    // The marquees: over both layers, and beside A.
    let marquees = [None, Some([50, 50, 350, 350]), Some([600, 500, 100, 100])];
    for last in [box_scale(), matrix_scale()] {
        for linked in [false, true] {
            for marquee in marquees {
                let (mut s, bg, a) = scaled_by(last.clone());
                if linked {
                    link_to(&mut s, bg, a);
                } else {
                    select_both(&mut s, bg);
                }
                if let Some([x, y, width, height]) = marquee {
                    s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
                }
                again_halves_both(&mut s, bg, a, &format!("{last}, linked {linked}, marquee {marquee:?}"));
            }
        }
    }
}

/// Black is the default pixel of a surface without alpha, so it is no "content" there, but it shows and is
/// scaled as on a Background stored with alpha (whose edge the bicubic variants soften).
#[test]
fn the_black_of_a_background_without_alpha_stays_opaque() {
    let by = |interpolation: &str| json!({"matrix": [0.5, 0, 0, 0.5, 100, 100], "interpolation": interpolation});
    for last in [box_scale(), by("nearest"), by("bilinear"), by("bicubic"), by("bicubicAutomatic")] {
        for white in [Rect::EMPTY, Rect::new(300, 200, 700, 500)] {
            let scaled = |alpha: bool| {
                let (mut s, bg, _) = scaled_by(last.clone());
                s.edit("black", |doc, _| {
                    let canvas = doc.bounds();
                    let surf = doc.layer_mut(bg).unwrap().surface_mut().unwrap();
                    let fmt = surf.format();
                    *surf = Surface::new(PixelFormat::new(fmt.mode, fmt.sample, alpha));
                    if alpha {
                        surf.fill_rect(canvas, &[0.0, 0.0, 0.0, 1.0]);
                        surf.fill_rect(white, &[1.0; 4]);
                    } else {
                        surf.fill_rect(white, &[1.0; 3]);
                    }
                    Ok(())
                })
                .unwrap();
                select_both(&mut s, bg);
                s.execute(AGAIN, json!({})).unwrap();
                s.active().unwrap().doc.layer(bg).unwrap().surface().unwrap().clone()
            };
            let (surf, stored) = (scaled(false), scaled(true));
            let case = format!("{last}, white {white:?}");
            assert_eq!((surf.content_bounds(), stored.content_bounds()), (HALVED_CANVAS, HALVED_CANVAS), "{case}");
            for (x, y) in [(100, 100), (599, 100), (100, 449), (599, 449), (110, 110), (250, 200), (350, 275), (99, 100), (600, 100), (100, 450)] {
                assert_eq!(surf.rgba(x, y), stored.rgba(x, y), "{case}: {x},{y}");
            }
            assert_eq!(surf.rgba(110, 110), [0.0, 0.0, 0.0, 1.0], "{case}: the black margin");
            let middle = if white.is_empty() { [0.0, 0.0, 0.0, 1.0] } else { [1.0; 4] };
            assert_eq!(surf.rgba(350, 275), middle, "{case}");
        }
    }
}

#[test]
fn a_recorded_again_plays_back_with_the_background_selected() {
    let (mut s, bg, a) = scaled_by(box_scale());
    select_both(&mut s, bg);
    s.execute("actions.record", json!({"name": "Halve"})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s.undo();
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    select_both(&mut s, bg);
    let played = s.execute("actions.play", json!({"action": "Halve"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!((bounds(&s, bg), bounds(&s, a)), (HALVED_CANVAS, HALVED_A));
}

#[test]
fn a_locked_layer_among_them_still_refuses_and_leaves_the_background() {
    let (mut s, bg, a) = scaled_by(box_scale());
    s.execute("layer.setProps", json!({"layer": a.0, "locks": {"position": true}})).unwrap();
    select_both(&mut s, bg);
    s.execute("select.rect", json!({"x": 50, "y": 50, "width": 350, "height": 350})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let error = s.execute(AGAIN, json!({})).unwrap_err().to_string();
    assert!(error.contains("locked"), "{error}");
    assert!(s.active().unwrap().doc == before);
}

#[test]
fn without_the_background_again_keeps_to_the_selected_pixels() {
    let (mut s, bg, a) = scaled_by(matrix_scale());
    s.execute("select.rect", json!({"x": 150, "y": 150, "width": 50, "height": 100})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    let st = s.active().unwrap();
    assert!(st.doc.is_background(bg) && st.doc.selection.is_some());
    assert_eq!(bounds(&s, a).x1, 250, "the unselected half of A stays");
}

#[test]
fn free_transform_still_refuses_the_background_and_leaves_a_linked_one() {
    let (mut s, bg, a) = scaled_by(box_scale());
    select_both(&mut s, bg);
    let before = s.active().unwrap().doc.clone();
    for p in [matrix_scale(), json!({"matrix": [1, 0, 0, 1, 5, 0], "withBackground": false})] {
        let error = s.execute("edit.transform", p).unwrap_err().to_string();
        assert!(error.contains("\"Background\" is locked"), "{error}");
    }
    assert!(s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 5, 0], "withBackground": "yes"})).is_err());
    assert!(s.active().unwrap().doc == before);

    link_to(&mut s, bg, a);
    s.execute("edit.transform", matrix_scale()).unwrap();
    assert!(s.active().unwrap().doc.is_background(bg));
    assert_eq!(bounds(&s, a), HALVED_A);
}

/// A relative Free Transform with `withBackground` moves whole layers and drops the selection, so it
/// scales about the layers' whole bounds, not the selection's (#17071 review).
#[test]
fn a_relative_scale_with_the_background_ignores_the_selection_frame() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.background().unwrap().id;
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    select_both(&mut s, bg);
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap();
    s.execute("edit.transform", json!({"withBackground": true, "scaleX": 50, "scaleY": 50, "interpolation": "nearest"})).unwrap();
    assert_eq!(bounds(&s, bg), HALVED_CANVAS.translate(150, 75), "halved about the canvas centre 500,350");
}
