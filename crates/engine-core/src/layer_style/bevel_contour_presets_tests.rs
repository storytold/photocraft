//! #26898: the built-in Cove - Deep and Cone contours on a bevel, against the reference application's pixels (#25685).
//!
//! The document is 400 x 300 px, grey (128, 128, 128), with an orange (255, 128, 0) rectangle at x 100..299,
//! y 75..224: Inner Bevel, Smooth, Depth 100 %, Up, Size 7 px, Soften 0, light 120° / 30°.
//! The highlights were measured with Linear Dodge (Add) at 50 %.

use photocraft_geom::Rect;
use serde_json::json;

use super::builtin_contour;
use crate::Session;

/// The red, green and blue of column x = 200 at y 75..81 and y 218..224, with `contour` at `range` percent.
fn edges(contour: &str, range: i32) -> Vec<[f32; 3]> {
    assert!(builtin_contour(contour).is_some());
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let grey = 128.0 / 255.0;
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 300), &[grey, grey, grey, 1.0]);
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(100, 75, 300, 225), &[1.0, grey, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let bevel = json!({
        "style": "inner", "technique": "smooth", "depth": 100, "direction": "up", "size": 7, "soften": 0,
        "angle": 120, "altitude": 30, "useGlobalLight": false,
        "highlightBlend": "screen", "highlightColor": "#ffffff", "highlightOpacity": 50,
        "shadowBlend": "multiply", "shadowColor": "#000000", "shadowOpacity": 50,
        "contour": true, "contourName": contour, "contourRange": range,
    });
    s.execute("layer.layerStyle.bevelEmboss", bevel).unwrap();
    let doc = &s.active().unwrap().doc;
    let image = photocraft_compose::render(doc, doc.bounds());
    let at = |y: i32| image.px[(y * 400 + 200) as usize];
    (75..82).chain(218..225).map(|y| [0, 1, 2].map(|c| (at(y)[c] * 255.0).round())).collect()
}

/// A pixel measured with Linear Dodge as Screen gives it. White at strength `a` lifts green 128 by `a * 255` with
/// Linear Dodge and by `a * 127` with Screen; red (255) and blue (0) come out alike, so blue tells `a`.
fn with_screen([red, green, blue]: [f32; 3]) -> [f32; 3] {
    if blue > 0.0 { [red, 128.0 + blue * 127.0 / 255.0, blue] } else { [red, green, blue] }
}

fn assert_near(contour: &str, range: i32, measured: [[f32; 3]; 14]) {
    let got = edges(contour, range);
    for (row, (got, want)) in got.iter().zip(measured.map(with_screen)).enumerate() {
        for c in 0..3 {
            assert!((got[c] - want[c]).abs() <= 3.0, "{contour} at {range} %, row {row}: {got:?}, measured {want:?}");
        }
    }
}

#[test]
fn cove_deep_is_flat_from_three_quarters_on() {
    const FLAT: [f32; 3] = [255.0, 128.0, 0.0];
    let top = [[255.0, 164.0, 36.0], [255.0, 212.0, 84.0], [255.0, 226.0, 98.0], [255.0, 229.0, 101.0], FLAT, FLAT, FLAT];
    let bottom = [FLAT, FLAT, FLAT, [127.0, 64.0, 0.0], [127.0, 64.0, 0.0], [132.0, 66.0, 0.0], [215.0, 108.0, 0.0]];
    let mut measured = [FLAT; 14];
    measured[..7].copy_from_slice(&top);
    measured[7..].copy_from_slice(&bottom);
    assert_near("Cove - Deep", 50, measured);
}

#[test]
fn cone_ends_as_steep_as_measured() {
    const SHADE: [f32; 3] = [127.0, 64.0, 0.0];
    let top = [[143.0, 72.0, 0.0], SHADE, SHADE, SHADE, SHADE, [132.0, 66.0, 0.0], [212.0, 106.0, 0.0]];
    let bottom = [
        [255.0, 166.0, 38.0],
        [255.0, 211.0, 83.0],
        [255.0, 227.0, 99.0],
        [255.0, 230.0, 102.0],
        [255.0, 231.0, 103.0],
        [255.0, 230.0, 102.0],
        [255.0, 207.0, 79.0],
    ];
    let mut measured = [SHADE; 14];
    measured[..7].copy_from_slice(&top);
    measured[7..].copy_from_slice(&bottom);
    assert_near("Cone", 100, measured);
}
