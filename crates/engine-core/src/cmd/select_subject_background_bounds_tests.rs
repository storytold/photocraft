//! Select Subject ends exactly at a hard-edged object on a flat picture (#31679).

use super::*;

const RECT: Rect = Rect { x0: 120, y0: 80, x1: 280, y1: 220 };

/// A 400 x 300 white Background with red mixed in by `cover(x, y)` (0 to 1), after Select Subject.
fn subject_of(cover: impl Fn(i32, i32) -> f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "depth": 8})).unwrap();
    s.edit("paint", |doc, _| {
        let bg = doc.layers[0].surface_mut().unwrap();
        let n = bg.channels();
        let mut data = Vec::new();
        for (y, x) in (0..300).flat_map(|y| (0..400).map(move |x| (y, x))) {
            let c = cover(x, y);
            let red = [200.0, 30.0, 30.0].map(|v: f32| 1.0 + (v / 255.0 - 1.0) * c);
            data.extend(red.into_iter().chain([1.0]).take(n));
        }
        bg.write_region(Rect::new(0, 0, 400, 300), &data);
        Ok(())
    })
    .unwrap();
    s.execute("select.subject", json!({})).unwrap();
    s
}

fn coverage(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().unwrap().sample_channel(x, y, 0)
}

#[test]
fn a_hard_edged_rectangle_is_selected_exactly() {
    let inside = |x: i32, y: i32| (RECT.x0..RECT.x1).contains(&x) && (RECT.y0..RECT.y1).contains(&y);
    let mut s = subject_of(|x, y| if inside(x, y) { 1.0 } else { 0.0 });
    for (y, x) in (0..300).flat_map(|y| (0..400).map(move |x| (y, x))) {
        assert_eq!(coverage(&s, x, y), if inside(x, y) { 1.0 } else { 0.0 }, "at {x}, {y}");
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_none());
}

/// Soft edges and slopes keep the softened rim.
#[test]
fn soft_and_sloped_edges_stay_softened() {
    // The rectangle with a ramp of six pixels, and a slope of one pixel in ten.
    let ramp = subject_of(|x, y| {
        let d = (x - RECT.x0).min(RECT.x1 - 1 - x).min(y - RECT.y0).min(RECT.y1 - 1 - y);
        ((d + 3) as f32 / 6.0).clamp(0.0, 1.0)
    });
    let slope = subject_of(|x, y| if (120..280).contains(&x) && y >= 80 + (x - 120) / 10 && y < 220 { 1.0 } else { 0.0 });
    for (name, s) in [("ramp", ramp), ("slope", slope)] {
        // Every column of the top side, away from the corners, has a partly selected pixel.
        for x in 140..260 {
            assert!((60..120).any(|y| (0.02..0.98).contains(&coverage(&s, x, y))), "{name}: column {x}");
        }
    }
}
