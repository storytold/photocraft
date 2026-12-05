//! #13040: repeated Protect Detail drags down a grey 96 | 160 step deepen the halo towards the
//! edge and add no opposite lobe further out. Reference values are the issue's (40 px hard tip).

use serde_json::json;

use super::*;

const EDGE: i32 = 60;

fn session(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8, "mode": "rgb"})).unwrap();
    s
}

fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn paint_layer(s: &mut Session, f: impl Fn(i32, i32) -> [f32; 4]) {
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                data.extend(photocraft_raster::from_rgba(&fmt, f(x, y)));
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
}

/// Grey levels (8-bit) of row 100, x `EDGE - 14 .. EDGE + 14`, after `passes` drags.
fn drags(strength: u32, passes: usize) -> Vec<Vec<i32>> {
    let mut s = session(120, 200);
    paint_layer(&mut s, |x, _| {
        let v = if x < EDGE { 96.0 } else { 160.0 } / 255.0;
        [v, v, v, 1.0]
    });
    (0..passes)
        .map(|_| {
            s.execute("paint.sharpen", json!({"points": [[EDGE, 30], [EDGE, 170]], "size": 40, "hardness": 100, "strength": strength})).unwrap();
            (EDGE - 14..EDGE + 14).map(|x| (rgba(&s, x, 100)[0] * 255.0).round() as i32).collect()
        })
        .collect()
}

#[test]
fn three_drags_deepen_the_halo_without_an_outer_lobe() {
    let rows = drags(100, 3);
    for (pass, row) in rows.iter().enumerate() {
        let (dark, light) = row.split_at(14);
        assert!(dark.iter().all(|&v| v <= 96 + 3), "pass {}: the dark side rises above its level: {row:?}", pass + 1);
        assert!(light.iter().all(|&v| v >= 160 - 3), "pass {}: the light side falls below its level: {row:?}", pass + 1);
    }
    let last = &rows[2];
    assert!(last[11..14].iter().all(|&v| v <= 10 + 15), "x 397-399 reach the dark end: {last:?}");
    assert!((200 - 15..=233 + 15).contains(&last[14]), "x 400 = {}: {last:?}", last[14]);
    // Each drag deepens the edge.
    assert!(rows.windows(2).all(|w| w[1][13] < w[0][13] && w[1][14] > w[0][14]), "{rows:?}");
}

#[test]
fn one_drag_at_half_strength_moves_the_edge_pixels_gently() {
    let row = &drags(50, 1)[0];
    assert!((78 - 5..=86 + 5).contains(&row[13]), "x 399 = {}: {row:?}", row[13]);
    assert!((162 - 5..=165 + 5).contains(&row[14]), "x 400 = {}: {row:?}", row[14]);
}
