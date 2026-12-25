//! #30395: the median of 8-bit gray values is the smallest one with at least half of the pixels, rounded down, at or below it.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// The rows a recording of these gray levels gives, one selected pixel each. The pixels at `apart` stand alone.
fn rows(depth: u32, levels: &[u16], apart: usize) -> Vec<Value> {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 3, "mode": "grayscale", "depth": depth, "background": "white"})).unwrap();
    // The last `apart` pixels go to the third row with a gap between them, so each is a piece of its own.
    let place = |i: usize| if i < levels.len() - apart { (i as i32, 0) } else { (2 * i as i32, 2) };
    let full = if depth == 8 { 255.0 } else { 32768.0 };
    s.edit("pixels", |doc, _| {
        let surface = doc.background_mut().unwrap().surface_mut().unwrap();
        for (i, level) in levels.iter().enumerate() {
            let (x, y) = place(i);
            surface.fill_rect(Rect::new(x, y, x + 1, y + 1), &[f32::from(*level) / full, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    for i in 0..levels.len() {
        let (x, y) = place(i);
        s.execute("select.rect", json!({"x": x, "y": y, "width": 1, "height": 1, "mode": "add"})).unwrap();
    }
    let reply = s.execute("image.analysis.recordMeasurements", json!({"source": "selection"})).unwrap();
    reply["rows"].as_array().unwrap().iter().map(|row| row["values"]["grayMedian"].clone()).collect()
}

#[test]
fn eight_bit_medians_match_the_measured_ones() {
    for (levels, want) in [
        (&[255][..], 0.0),
        (&[128], 0.0),
        (&[0], 0.0),
        (&[0, 255], 0.0),
        (&[255, 255], 255.0),
        (&[0, 0, 255], 0.0),
        (&[0, 255, 255], 0.0),
        (&[255, 255, 255], 255.0),
        (&[10, 20, 30, 40, 50], 20.0),
    ] {
        assert_eq!(rows(8, levels, 0)[0], json!(want), "{levels:?}");
    }
}

#[test]
fn the_summary_of_several_pieces_counts_all_pixels() {
    // One piece of 0, 255 and two pixels on their own: five pixels, of which two are at or below 10.
    let medians = rows(8, &[0, 255, 10, 90, 200], 3);
    assert_eq!(medians, [json!(10.0), json!(0.0), json!(0.0), json!(0.0), json!(0.0)], "the summary and four pieces");
}

#[test]
fn sixteen_bit_documents_keep_the_middle_value() {
    assert_eq!(rows(16, &[0, 32768, 32768], 0)[0], json!(32768.0));
    assert_eq!(rows(16, &[32768], 0)[0], json!(32768.0));
}
