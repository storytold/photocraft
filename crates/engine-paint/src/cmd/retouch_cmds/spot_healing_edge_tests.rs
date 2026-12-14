//! #12586: original synthetic flat-colour edges, blemishes and command/history controls.
use crate::{EngineError, Result, Session};
use photocraft_geom::Rect;
use serde_json::json;

const GRAY: [u8; 3] = [128, 128, 128];
const GREEN: [u8; 3] = [40, 160, 60];
const RED: [u8; 3] = [220, 30, 30];

fn fixture(w: u32, h: u32, depth: u32, color: impl Fn(i32, i32) -> [u8; 3]) -> Result<Session> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":w,"height":h,"depth":depth,"mode":"rgb","background":"#808080"}))?;
    s.execute("tools.setBrush", json!({"brush":{"smoothing":{"catchUpOnEnd":true}}}))?;
    s.edit("Synthetic fixture", |doc, active| {
        let bounds = doc.bounds();
        let layer = active.and_then(|id| doc.layer_mut(id)).ok_or_else(|| EngineError::Other("test fixture has no active layer".into()))?;
        let surface = layer.surface_mut().ok_or_else(|| EngineError::Other("test fixture needs pixels".into()))?;
        let format = surface.format();
        let mut data = Vec::new();
        for y in bounds.y0..bounds.y1 {
            for x in bounds.x0..bounds.x1 {
                let c = color(x, y);
                data.extend(photocraft_raster::from_rgba(&format, [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]));
            }
        }
        surface.write_region(bounds, &data);
        Ok(())
    })?;
    Ok(s)
}

fn rgb(s: &Session, x: i32, y: i32) -> Option<[u8; 3]> {
    let state = s.active()?;
    let p = state.doc.layer(state.active_layer?)?.surface()?.rgba(x, y);
    Some(std::array::from_fn(|c| (p[c] * 255.0).round().clamp(0.0, 255.0) as u8))
}
fn near(actual: [u8; 3], expected: [u8; 3], tolerance: u8) -> bool {
    actual.into_iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

#[test]
fn content_aware_stroke_retains_the_reported_flat_edge_as_one_undoable_step() {
    let mut s = fixture(800, 600, 8, |x, y| {
        if (395..405).contains(&x) && (350..600).contains(&y) {
            RED
        } else if x < 400 {
            GRAY
        } else {
            GREEN
        }
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let count = s.active().unwrap().history.past_len();
    s.execute("paint.spotHealing", json!({"points":[[400,360],[400,480]],"size":40,"hardness":100,"type":"contentAware"})).unwrap();
    for y in [380, 420, 460] {
        for x in [404, 408, 412] {
            let p = rgb(&s, x, y).unwrap();
            assert!(near(p, GREEN, 10), "green side {x},{y}: {p:?}");
        }
    }
    for x in [380, 388, 396] {
        let p = rgb(&s, x, 380).unwrap();
        assert!(near(p, GRAY, 10), "gray side {x},380: {p:?}");
    }
    for y in 360..=480 {
        for x in 395..405 {
            let p = rgb(&s, x, y).unwrap();
            assert!(p[0] <= GRAY[0] + 10, "the removed red does not remain at {x},{y}: {p:?}");
        }
    }
    assert_eq!(rgb(&s, 450, 420), Some(GREEN));
    assert_eq!(rgb(&s, 400, 540), Some(RED), "outside the stroke remains untouched");
    assert_eq!(s.active().unwrap().history.past_len(), count + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Spot Healing Brush"));
    let after = s.active().unwrap().doc.clone();
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
}

#[test]
fn a_flat_black_spot_still_heals_to_its_surroundings_at_every_rgb_depth() {
    for (w, h, x, y, depth) in [(800, 600, 200, 200, 8), (128, 128, 64, 64, 16), (128, 128, 64, 64, 32)] {
        let mut s = fixture(w, h, depth, |px, py| if (x - 10..x + 10).contains(&px) && (y - 10..y + 10).contains(&py) { [0; 3] } else { GRAY }).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.past_len();
        s.execute("paint.spotHealing", json!({"points":[[x,y]],"size":40,"hardness":100,"type":"contentAware"})).unwrap();
        let p = rgb(&s, x, y).unwrap();
        assert!(near(p, GRAY, 1), "{depth}-bit flat fill: {p:?}");
        assert_eq!(s.active().unwrap().history.past_len(), count + 1);
        let after = s.active().unwrap().doc.clone();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
    }
}

#[test]
fn an_independent_mirrored_edge_keeps_both_source_colours() {
    let (left, right, mark) = ([32, 96, 160], [208, 176, 64], [192, 16, 96]);
    for mirror in [false, true] {
        let map = |x| if mirror { 127 - x } else { x };
        let mut s = fixture(128, 112, 8, |x, y| {
            let x = map(x);
            if (62..66).contains(&x) && (20..100).contains(&y) {
                mark
            } else if x < 64 {
                left
            } else {
                right
            }
        })
        .unwrap();
        s.execute("paint.spotHealing", json!({"points":[[map(64),28],[map(64),84]],"size":20,"hardness":100,"type":"contentAware"})).unwrap();
        for y in [40, 56, 72] {
            for (x, expected) in [(58, left), (70, right)] {
                let p = rgb(&s, map(x), y).unwrap();
                assert!(near(p, expected, 10), "mirror={mirror}, {x},{y}: {p:?}");
            }
        }
        let surface = s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
        let mut pixels = vec![[0.0; 4]; 128 * 112];
        surface.read_rgba_into(Rect::new(0, 0, 128, 112), &mut pixels);
        assert!(pixels.iter().flatten().all(|v| v.is_finite()));
    }
}

#[test]
fn reconstructed_flat_edge_keeps_opacity_selection_and_one_undoable_write() {
    let (left, right, mark) = ([32, 96, 160], [208, 176, 64], [192, 16, 96]);
    for opacity in [50u32, 100] {
        let mut s = fixture(128, 112, 8, |x, y| {
            if (62..66).contains(&x) && (20..100).contains(&y) {
                mark
            } else if x < 64 {
                left
            } else {
                right
            }
        })
        .unwrap();
        s.execute("select.rect", json!({"x":64,"y":40,"width":10,"height":24})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.past_len();
        s.execute("paint.spotHealing", json!({"points":[[64,28],[64,84]],"size":20,"hardness":100,"opacity":opacity,"type":"contentAware"})).unwrap();
        let expected =
            std::array::from_fn(|c| ((f64::from(mark[c]) * f64::from(100 - opacity) + f64::from(right[c]) * f64::from(opacity)) / 100.0).round() as u8);
        assert!(near(rgb(&s, 64, 56).unwrap(), expected, 1), "opacity={opacity}, expected{expected:?}");
        assert_eq!(rgb(&s, 63, 56), Some(mark), "outside the selection is not painted");
        assert_eq!(rgb(&s, 64, 72), Some(mark), "the selection also gates the stroke along its length");
        assert_eq!(rgb(&s, 90, 56), Some(right), "outside the stroke is untouched");
        assert_eq!(rgb(&s, 64, 98), Some(mark), "the unselected continuation past the stroke is untouched");
        assert_eq!(s.active().unwrap().history.past_len(), count + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Spot Healing Brush"));
        let after = s.active().unwrap().doc.clone();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
    }
}
