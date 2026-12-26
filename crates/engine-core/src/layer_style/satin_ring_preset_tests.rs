//! #17342: the built-in Ring contour through `layer.layerStyle.satin` lands on the measured Satin
//! columns of the #14984 test document on every row, y 100 included.
//!
//! The document: 400 x 300 px, RGB 8 bit, white Background, a pixel layer with an orange
//! (255, 128, 0) rectangle at x 100..=299, y 75..=224. Black Satin, Normal, Opacity 100 %, Angle 90,
//! Distance 20, Size 10, Invert off, contour "Ring". The tables are the G channel of the flattened
//! image down column x 200 from y 75 to y 224, written as the issue writes them: `0x11` is the
//! value 0 eleven times in a row.

use crate::Session;
use serde_json::json;

const W: usize = 400;

/// Measured with Anti-aliased off: the top half, the bottom half mirrors it.
const RING_OFF: &str = "0x11 4 12 25 43 69 102 126 124 94 46 12 1 13 37 64 89 108 121 128x46";
/// Measured with Anti-aliased on: the whole column.
const RING_ON: &str = "0x10 1 7 16 30 51 80 112 127 115 78 34 6 3 20 46 72 95 113 124 128x91 126 117 102 81 55 28 8 3 22 62 105 126 120 91 60 37 21 10 3 0x11";

/// The issue's run-length notation: `0x11` is 0 eleven times, a bare number is one value.
fn expand(spec: &str) -> Vec<f32> {
    let mut out = Vec::new();
    for t in spec.split_whitespace() {
        let (v, n) = t.split_once('x').unwrap_or((t, "1"));
        let (v, n): (f32, usize) = (v.parse().unwrap(), n.parse().unwrap());
        out.extend(std::iter::repeat_n(v, n));
    }
    out
}

/// The test document with the Ring Satin set through its command, flattened; the G channel of
/// column x 200 from y 75 to y 224 in 8-bit levels.
fn ring_column(anti_aliased: bool) -> Vec<f32> {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": W, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    // The orange rectangle on the pixel layer: `edit.fill` belongs to another engine crate.
    s.edit("fill", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 75..=224 {
            for x in 100..=299 {
                surf.write_pixel(x, y, &[1.0, 128.0 / 255.0, 0.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute(
        "layer.layerStyle.satin",
        json!({"blend": "Normal", "opacity": 100, "color": "#000000", "angle": 90, "distance": 20, "size": 10, "contour": "Ring", "antiAlias": anti_aliased, "invert": false}),
    )
    .unwrap();
    let d = &s.active().unwrap().doc;
    let px = photocraft_compose::render(d, d.bounds()).into_px();
    (75..=224).map(|y| (px[y * W + 200][1] * 255.0).round()).collect()
}

fn assert_within_3(got: &[f32], want: &[f32], what: &str) {
    assert_eq!(want.len(), 150, "{what}: the measured column has 150 rows");
    assert_eq!(got.len(), want.len(), "{what}: the rendered column has 150 rows");
    for (i, (got, want)) in got.iter().zip(want).enumerate() {
        assert!((got - want).abs() <= 3.0, "{what}, y {}: G {got} vs measured {want} (within 3)", 75 + i);
    }
}

/// Done when: Ring with Anti-aliased on is within 3 levels of the measured column on every row,
/// including y 100 (68 against 72 with the preset point at 0.914 left at 0.547).
#[test]
fn anti_aliased_ring_satin_lands_on_every_measured_row() {
    assert_within_3(&ring_column(true), &expand(RING_ON), "Ring, Anti-aliased");
}

/// Done when: Anti-aliased off stays on the measured off column; lifting the preset point must not
/// push any row of it past 3 levels.
#[test]
fn ring_satin_without_anti_alias_stays_on_the_measured_column() {
    let mut want = expand(RING_OFF);
    let mut bottom = want.clone();
    bottom.reverse();
    want.extend(bottom);
    assert_within_3(&ring_column(false), &want, "Ring, Anti-aliased off");
}
