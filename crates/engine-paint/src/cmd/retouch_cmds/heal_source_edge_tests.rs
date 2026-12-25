//! #33232: the Healing Brush with a source that ends inside the dab, past the canvas edge or over
//! transparent pixels. The spot heals to the ground around it, with no smear where the source ends.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Size;

use super::*;

const GREY: f32 = 128.0 / 255.0;

fn fill(s: &mut Session, r: [i32; 4], color: &str) {
    s.execute("select.rect", json!({"x": r[0], "y": r[1], "width": r[2], "height": r[3]})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

/// The RGBA levels of layer `layer` over the whole 80 x 60 canvas.
fn levels(s: &Session, layer: usize) -> Vec<Vec<i32>> {
    let surf = s.active().unwrap().doc.layers[layer].surface().unwrap();
    (0..60).flat_map(|y| (0..80).map(move |x| surf.rgba(x, y).iter().map(|v| (v * 255.0).round() as i32).collect())).collect()
}

#[test]
fn a_source_that_ends_inside_the_dab_leaves_no_smear() {
    // (what, layer, spot, source, click), with a 24 px tip.
    let cases =
        [("source past the canvas edge", 0, [45, 25, 10, 10], [5, 30], [50, 30]), ("source over transparency", 1, [40, 20, 10, 10], [25, 42], [45, 25])];
    for (what, layer, spot, source, click) in cases {
        let mut s = crate::session();
        s.add_document(Document::with_background("t", Size::new(80, 60), ColorMode::Rgb, SampleType::U8, Color::rgb(GREY, GREY, GREY)), None);
        if layer == 1 {
            s.execute("layer.new.layer", json!({})).unwrap();
            fill(&mut s, [20, 5, 50, 50], "#808080");
        }
        let clean = levels(&s, layer);
        fill(&mut s, spot, "#000000");
        assert_ne!(levels(&s, layer), clean, "{what}: the spot is there");
        s.execute("paint.healingBrush", json!({"points": [click], "source": source, "size": 24, "hardness": 100})).unwrap();
        for (i, (got, want)) in levels(&s, layer).iter().zip(&clean).enumerate() {
            assert_eq!(got, want, "{what}: ({}, {})", i % 80, i / 80);
        }
    }
}

#[test]
fn a_source_of_another_tone_passes_unshifted_where_it_ends() {
    // Grey left half, green right half. The source ends 5 px into the dab, at x 55.
    let mut s = crate::session();
    s.add_document(Document::with_background("t", Size::new(80, 60), ColorMode::Rgb, SampleType::U8, Color::rgb(GREY, GREY, GREY)), None);
    fill(&mut s, [40, 0, 40, 60], "#28a03c");
    s.execute("paint.healingBrush", json!({"points": [[60, 30]], "source": [5, 30], "size": 24, "hardness": 100})).unwrap();
    let red = |x: usize| levels(&s, 0)[30 * 80 + x][0];
    assert_eq!(red(54), 40, "no source: the green stays");
    assert!((110..=128).contains(&red(55)), "the source keeps its grey where it ends: {}", red(55));
    assert!(red(70) < 70, "the far side blends into the green: {}", red(70));
}
