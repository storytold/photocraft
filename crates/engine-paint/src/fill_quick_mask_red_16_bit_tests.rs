//! Edit › Fill with a colour into the Quick Mask of an RGB 16-bit document weighs the colour on the 0..=32768 grid:
//! pure red lands just under 76.5/255, so leaving Quick Mask selects 76, where RGB/8 selects 77 (#28220).

use crate::Session;
use serde_json::json;

/// An RGB document whose Quick Mask was filled with `hex`.
fn filled(depth: u32, hex: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": hex})).unwrap();
    s
}

/// The selection's level (0..=255) after filling the Quick Mask with `hex` and leaving it.
fn selected_level(depth: u32, hex: &str) -> f32 {
    let mut s = filled(depth, hex);
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().expect("a selection");
    (selection.pixel(10, 10)[0] * 255.0).round()
}

#[test]
fn leaving_a_16_bit_quick_mask_selects_the_measured_levels() {
    for (hex, want) in [("#ff0000", 76.0), ("#c81e1e", 81.0), ("#1e1ec8", 49.0), ("#00ff00", 150.0)] {
        assert_eq!(selected_level(16, hex), want, "{hex}");
    }
}

#[test]
fn leaving_an_8_bit_quick_mask_keeps_77_for_red() {
    assert_eq!(selected_level(8, "#ff0000"), 77.0);
}

#[test]
fn the_16_bit_mask_holds_the_measured_values() {
    // Read from the reference application, in levels of 255; one 16-bit step is 1/257 of a level.
    let measured = [
        ("#ff0000", 76.498),
        ("#c81e1e", 81.004),
        ("#1e1ec8", 48.700),
        ("#00ff00", 150.447),
        ("#0000ff", 28.047),
        ("#ffff00", 226.953),
        ("#1ec878", 140.198),
        ("#404040", 64.000),
        ("#808080", 127.996),
        ("#bfbfbf", 191.000),
    ];
    for (hex, want) in measured {
        let s = filled(16, hex);
        let mask = s.active().unwrap().doc.quick_mask.as_ref().expect("in Quick Mask");
        let got = mask.surface.pixel(10, 10)[0] * 255.0;
        // The nearest 16-bit step, plus half the last digit of the table's three decimals.
        assert!((got - want).abs() <= 0.5 / 257.0 + 0.0005, "{hex}: the mask holds {got}, measured {want}");
    }
}
