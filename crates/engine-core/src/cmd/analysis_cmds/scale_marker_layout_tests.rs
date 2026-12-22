//! The Place Scale Marker layout measured in the reference application (#25871): the bar is 4 / 5 / 9 px tall at
//! 72 / 150 / 300 ppi whatever the caption's size, a caption under the bar has its baseline on 95 % of the height,
//! one over the bar sits a resolution-dependent gap above it, and a fractional length ends in a partly covered pixel.

use super::*;

/// Places a marker on a white `w` x `h` document at `ppi` with 1 px = 1 px, and returns its bar rows (top, bottom
/// exclusive) and the caption's baseline (`None` without a caption).
fn place(w: u32, h: u32, ppi: f64, extra: Value) -> (i64, i64, Option<f64>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "resolution": ppi, "background": "white"})).unwrap();
    let mut p = json!({"length": 10, "color": "black"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let r = s.execute("image.analysis.placeScaleMarker", p).unwrap();
    let rect: Vec<i64> = r["barRect"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
    let baseline = r["text"].as_u64().map(|id| {
        let d = &s.active().unwrap().doc;
        let (_, _, layer) = d.walk().into_iter().find(|(_, _, l)| l.id.0 == id).unwrap();
        let photocraft_doc::LayerContent::Text(t) = &layer.content else { panic!("the caption is text") };
        t.transform.m[5]
    });
    (rect[1], rect[3], baseline)
}

fn within(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.0
}

/// One row of the issue's table: document width, height and resolution, the command's options, the bar's top and
/// bottom, and the caption's baseline (`None` without a caption).
type LayoutRow = (u32, u32, f64, Value, (i64, i64), Option<f64>);

/// Every row of the issue's table: bar top and bottom and the caption's baseline, within 1 px.
#[test]
fn bar_and_caption_match_the_measured_layout() {
    #[rustfmt::skip]
    let rows: [LayoutRow; 10] = [
        (400, 300, 72.0, json!({"textPosition": "bottom", "fontSize": 4}), (272, 276), Some(285.0)),
        (400, 300, 72.0, json!({"textPosition": "bottom", "fontSize": 18}), (258, 262), Some(285.0)),
        (4000, 3000, 72.0, json!({"textPosition": "bottom", "fontSize": 4}), (2837, 2841), Some(2850.0)),
        (1000, 600, 150.0, json!({"textPosition": "bottom", "fontSize": 12}), (535, 540), Some(570.0)),
        (1000, 600, 300.0, json!({"textPosition": "bottom", "fontSize": 12}), (501, 510), Some(570.0)),
        (400, 300, 72.0, json!({"textPosition": "top", "fontSize": 12}), (281, 285), Some(276.0)),
        (400, 300, 72.0, json!({"textPosition": "top", "fontSize": 4}), (281, 285), Some(276.0)),
        (1000, 600, 150.0, json!({"textPosition": "top", "fontSize": 12}), (565, 570), Some(560.625)),
        (1000, 600, 300.0, json!({"textPosition": "top", "fontSize": 12}), (561, 570), Some(551.25)),
        (400, 300, 72.0, json!({"displayText": false}), (281, 285), None),
    ];
    for (w, h, ppi, p, (top, bottom), baseline) in rows {
        let got = place(w, h, ppi, p.clone());
        let case = format!("{w}x{h} @{ppi} {p}: {got:?}");
        assert!((got.0 - top).abs() <= 1 && (got.1 - bottom).abs() <= 1, "bar rows {case}");
        match (got.2, baseline) {
            (Some(g), Some(b)) => assert!(within(g, b), "baseline {case}"),
            (None, None) => {}
            _ => panic!("caption {case}"),
        }
    }
}

/// The bar's height follows the resolution only: the same at 4 pt and 72 pt.
#[test]
fn the_bar_height_does_not_follow_the_font_size() {
    for (ppi, height) in [(72.0, 4), (150.0, 5), (300.0, 9)] {
        for size in [4, 72] {
            let (top, bottom, _) = place(4000, 3000, ppi, json!({"fontSize": size}));
            assert_eq!(bottom - top, height, "{ppi} ppi, {size} pt");
        }
    }
}

/// A 2.5 px bar at x = 20: pixels 20 and 21 fully covered, 22 about half, 23 empty.
#[test]
fn a_fractional_length_ends_in_a_partly_covered_pixel() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 5, "logicalLength": 2, "units": "mm"})).unwrap();
    let r = s.execute("image.analysis.placeScaleMarker", json!({"length": 1, "displayText": false, "color": "black"})).unwrap();
    assert_eq!(r["pixels"], 2.5);
    let y = r["barRect"][1].as_i64().unwrap() as i32;
    let d = &s.active().unwrap().doc;
    let (_, _, bar) = d.walk().into_iter().find(|(_, _, l)| l.name == "Marker Graphic").unwrap();
    let alpha = |x| bar.surface().unwrap().rgba(x, y)[3];
    assert!(alpha(20) > 0.99 && alpha(21) > 0.99, "whole pixels: {} {}", alpha(20), alpha(21));
    assert!((0.3..0.7).contains(&alpha(22)), "the last pixel is about half: {}", alpha(22));
    assert!(alpha(23) < 0.01, "nothing past the end: {}", alpha(23));
}

/// CodeRabbit: a fraction that stores as alpha 0 leaves no tail, and `barRect` ends where the visible bar does; the
/// same fraction in 16 bits is visible and kept.
#[test]
fn a_fraction_that_stores_as_no_alpha_leaves_no_tail() {
    let end = |depth: u32| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "depth": depth, "background": "white"})).unwrap();
        s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 1000, "logicalLength": 1000, "units": "px"})).unwrap();
        // 10.001 px from x = 20: the last column covers 0.001, under half of an 8-bit step (0.00196).
        let r = s.execute("image.analysis.placeScaleMarker", json!({"length": 10.001, "displayText": false, "color": "black"})).unwrap();
        r["barRect"][2].as_i64().unwrap()
    };
    assert_eq!(end(8), 30, "8-bit: the bar ends at x = 30");
    assert_eq!(end(16), 31, "16-bit: the 0.001 tail is stored as alpha, so the bar reaches x = 31");
}

/// autocraft-bot: in a 32-bit document the rounding noise of `length / factor` (27 / (3 / 11) is 99.00000000000001) is not
/// coverage, so it adds no tail column and `barRect` ends where the 99 px bar does.
#[test]
fn rounding_noise_in_the_length_leaves_no_tail_in_a_32_bit_document() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "depth": 32, "background": "white"})).unwrap();
    s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 11, "logicalLength": 3, "units": "px"})).unwrap();
    // 27 / (3 / 11) is 99.00000000000001 px, and 20 + that is 119.00000000000001.
    let r = s.execute("image.analysis.placeScaleMarker", json!({"length": 27, "displayText": false, "color": "black"})).unwrap();
    assert_eq!(r["barRect"][2], 119, "the bar is 99 px from x = 20");
}
