//! #33313: the Magic Wand leaves a colour of another hue. The rule and the opaque 8- and
//! 16-bit tables are measured in the reference application, from a click on (100, 100, 100) with
//! Contiguous and Anti-alias off; the partly transparent and one-channel cases follow measured samples.

use photocraft_doc::{ColorMode, Document, Layer, SampleType, Size};

use super::*;

/// A one-row document with the seed (100, 100, 100) first and then `colours`, all at `alpha`.
fn swatches(depth: SampleType, alpha: u8, colours: &[[u8; 3]]) -> Session {
    let mut doc = Document::new("Swatches", Size::new(1 + colours.len() as u32, 1), ColorMode::Rgb, depth);
    let mut layer = Layer::raster("Swatches", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    for (x, [r, g, b]) in std::iter::once(&[100; 3]).chain(colours).enumerate() {
        surface.write_pixel(x as i32, 0, &[*r, *g, *b, alpha].map(|v| f32::from(v) / 255.0));
    }
    doc.layers.push(layer);
    let mut s = crate::session();
    s.add_document(doc, None);
    s
}

/// Which of `colours` a click on the seed selects.
fn taken(s: &mut Session, tolerance: u32, colours: &[[u8; 3]]) -> Vec<[u8; 3]> {
    s.execute("select.magicWand", json!({"x": 0, "y": 0, "tolerance": tolerance, "contiguous": false, "antiAlias": false})).unwrap();
    let mask = s.active().unwrap().doc.selection.as_ref().unwrap();
    colours.iter().enumerate().filter(|(i, _)| mask.sample_channel(1 + *i as i32, 0, 0) == 1.0).map(|(_, c)| *c).collect()
}

#[test]
fn opposite_channel_changes_put_a_colour_out_of_reach() {
    // Opposite changes first, then changes of one channel or in one direction.
    let hues = [[120, 80, 100], [70, 130, 100], [140, 60, 100], [130, 100, 100], [100, 130, 100], [100, 100, 130], [130, 130, 130], [120, 120, 120]];
    // On the boundary, where a plain spread of the three changes gives other answers.
    let edge = [[132, 100, 99], [116, 100, 83], [116, 83, 100], [132, 99, 100], [131, 100, 100]];
    for (depth, alpha) in [(SampleType::U8, 255), (SampleType::U16, 255), (SampleType::U8, 128)] {
        let mut s = swatches(depth, alpha, &hues);
        assert_eq!(taken(&mut s, 20, &hues), hues[7..], "{depth:?}, alpha {alpha}, Tolerance 20");
        assert_eq!(taken(&mut s, 30, &hues), hues[3..], "{depth:?}, alpha {alpha}, Tolerance 30");
        let at_40 = taken(&mut s, 40, &hues);
        assert!(at_40.contains(&hues[0]) && !at_40.contains(&hues[1]) && !at_40.contains(&hues[2]), "{depth:?}, alpha {alpha}, Tolerance 40: {at_40:?}");
        let mut s = swatches(depth, alpha, &edge);
        assert_eq!(taken(&mut s, 31, &edge), [[0u8; 3]; 0], "{depth:?}, alpha {alpha}, Tolerance 31");
        assert_eq!(taken(&mut s, 32, &edge), edge[2..], "{depth:?}, alpha {alpha}, Tolerance 32");
    }
}

#[test]
fn a_default_click_gives_another_hue_a_soft_edge_at_most() {
    // Tolerance 32, Contiguous and Anti-alias on: every channel is within 30 in both neighbours.
    for (neighbour, whole) in [([130, 70, 100], false), ([130, 130, 130], true)] {
        let mut s = swatches(SampleType::U8, 255, &[neighbour]);
        s.execute("select.magicWand", json!({"x": 0, "y": 0})).unwrap();
        let edge = s.active().unwrap().doc.selection.as_ref().unwrap().sample_channel(1, 0, 0);
        if whole {
            assert_eq!(edge, 1.0, "{neighbour:?}: {edge}");
        } else {
            assert!(edge > 0.0 && edge < 1.0, "{neighbour:?}: {edge}");
        }
    }
}

#[test]
fn one_targeted_channel_is_compared_on_its_own() {
    // The composite leaves both at Tolerance 31; red alone is 31 away in the first, 32 in the second.
    let colours = [[131, 0, 200], [132, 100, 100]];
    let mut s = swatches(SampleType::U8, 255, &colours);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(taken(&mut s, 31, &colours), colours[..1]);
}
