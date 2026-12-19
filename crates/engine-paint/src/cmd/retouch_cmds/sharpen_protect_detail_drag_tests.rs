//! #13040: repeated Protect Detail drags down a grey 96 | 160 step deepen the halo towards the
//! edge and add no opposite lobe further out. The tests assert relations only, not reference
//! pixel values (clean-room standard, section 2.3).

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

/// Grey levels (8-bit) of row 100, x `EDGE - 14 .. EDGE + 14`, after each of `passes` drags at
/// `spacing` (percent of the tip, `None` = the brush default).
fn drags(strength: u32, passes: usize, spacing: Option<u32>) -> Vec<Vec<i32>> {
    let mut s = session(120, 200);
    paint_layer(&mut s, |x, _| {
        let v = if x < EDGE { 96.0 } else { 160.0 } / 255.0;
        [v, v, v, 1.0]
    });
    (0..passes)
        .map(|_| {
            let mut p = json!({"points": [[EDGE, 30], [EDGE, 170]], "size": 40, "hardness": 100, "strength": strength});
            if let Some(sp) = spacing {
                p["spacing"] = json!(sp);
            }
            s.execute("paint.sharpen", p).unwrap();
            (EDGE - 14..EDGE + 14).map(|x| (rgba(&s, x, 100)[0] * 255.0).round() as i32).collect()
        })
        .collect()
}

#[test]
fn repeated_drags_never_cross_the_original_levels() {
    for strength in [50, 100] {
        for (pass, row) in drags(strength, 3, None).iter().enumerate() {
            let (dark, light) = row.split_at(14);
            assert!(dark.iter().all(|&v| v <= 96), "{strength} % pass {}: the dark side rises above its level: {row:?}", pass + 1);
            assert!(light.iter().all(|&v| v >= 160), "{strength} % pass {}: the light side falls below its level: {row:?}", pass + 1);
        }
    }
}

#[test]
fn repeated_drags_deepen_the_edge_pixels_monotonically() {
    for strength in [50, 100] {
        let rows = drags(strength, 3, None);
        assert!(rows.windows(2).all(|w| w[1][13] < w[0][13] && w[1][14] > w[0][14]), "{strength} %: {rows:?}");
        // The halo gets deeper towards the edge on each side.
        for row in &rows {
            assert!(row[..14].windows(2).all(|w| w[0] >= w[1]) && row[14..].windows(2).all(|w| w[0] >= w[1]), "{strength} %: {row:?}");
        }
    }
}

#[test]
fn a_drag_over_a_uniform_area_changes_nothing() {
    let mut s = session(120, 200);
    paint_layer(&mut s, |_, _| [96.0 / 255.0, 96.0 / 255.0, 96.0 / 255.0, 1.0]);
    s.execute("paint.sharpen", json!({"points": [[EDGE, 30], [EDGE, 170]], "size": 40, "hardness": 100, "strength": 100})).unwrap();
    let before = rgba(&s, 5, 5);
    for (x, y) in [(EDGE, 100), (EDGE - 15, 60), (EDGE + 15, 140)] {
        assert_eq!(rgba(&s, x, y), before);
    }
}

#[test]
fn a_third_spacing_drag_leaves_no_bands_and_still_deepens() {
    // #12938: no 0/255 pattern at 1/3 spacing. (At 50 % the third-spacing edge pixel after three
    // drags is 73 against 67 at quarter spacing: close, not equal, so only the relations are checked.)
    for strength in [50, 100] {
        let rows = drags(strength, 3, Some(33));
        for (pass, row) in rows.iter().enumerate() {
            assert!(row.iter().all(|v| (1..=254).contains(v)), "{strength} % pass {}: bands {row:?}", pass + 1);
            assert!(row[..14].iter().all(|&v| v <= 96) && row[14..].iter().all(|&v| v >= 160), "{strength} % pass {}: {row:?}", pass + 1);
        }
        assert!(rows.windows(2).all(|w| w[1][13] < w[0][13] && w[1][14] > w[0][14]), "{strength} %: {rows:?}");
    }
}

#[test]
fn the_source_keeps_the_pixels_a_stroke_found_and_grows_with_the_tiles_it_reads() {
    let rect = |x0, y0| Rect::new(x0, y0, x0 + 60, y0 + 60);
    let mut work = Region::new(Rect::new(0, 0, 4000, 4000), 1);
    work.data.iter_mut().enumerate().for_each(|(i, v)| *v = i as f32);
    let mut source = StrokeSource::default();
    // A long diagonal stroke of 4000 px: dabs 50 px apart, each reading its own 60 px square.
    for i in 0..79 {
        source.absorb(&work, rect(i * 50, i * 50));
        // A dab writes inside what it read; the source must keep the old values.
        for y in i * 50..i * 50 + 60 {
            for x in i * 50..i * 50 + 60 {
                work.px_mut(x, y)[0] = -1.0;
            }
        }
    }
    let read = source.read(rect(500, 500), 1);
    assert!((500..560).all(|y| (500..560).all(|x| read.px(x, y)[0] == (y * 4000 + x) as f32)), "pre-stroke pixels are kept");
    // Far fewer tiles than the 32 x 32 a dense copy of the whole area would cover.
    assert!(source.tiles.len() < 32 * 32 / 4, "{} tiles", source.tiles.len());
}
