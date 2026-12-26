//! #28570: the Pencil's Mode rows the reference application greys on the layer's pixels in Grayscale and Lab, on an
//! alpha channel and in Quick Mask, the same in the options bar and the canvas menu.

use serde_json::json;

use super::pencil_mode_list_channel_target_tests::{greyed, pencil_document};

const COLOUR: [&str; 6] = ["Darker Color", "Lighter Color", "Hue", "Saturation", "Color", "Luminosity"];
const FLOAT: [&str; 12] = [
    "Color Burn",
    "Linear Burn",
    "Screen",
    "Color Dodge",
    "Overlay",
    "Soft Light",
    "Hard Light",
    "Vivid Light",
    "Linear Light",
    "Pin Light",
    "Hard Mix",
    "Exclusion",
];
const LAB: [&str; 8] = ["Darken", "Color Burn", "Lighten", "Color Dodge", "Difference", "Exclusion", "Subtract", "Divide"];

fn sorted(rows: impl IntoIterator<Item = &'static str>) -> Vec<&'static str> {
    let mut rows: Vec<_> = rows.into_iter().collect();
    rows.sort_unstable();
    rows
}

#[test]
fn the_pencil_greys_the_measured_modes_in_gray_lab_alpha_and_quick_mask() {
    // 16 bits were not measured and keep every row, as RGB and CMYK pixels do.
    let pixels: [(&str, u32, Vec<&str>); 7] = [
        ("grayscale", 8, COLOUR.to_vec()),
        ("grayscale", 32, [&COLOUR[..], &FLOAT].concat()),
        ("lab", 8, LAB.to_vec()),
        ("rgb", 8, vec![]),
        ("cmyk", 8, vec![]),
        ("grayscale", 16, vec![]),
        ("lab", 16, vec![]),
    ];
    for (mode, depth, grey) in pixels {
        assert_eq!(sorted(greyed(&pencil_document(mode, depth))), sorted(grey), "{mode}/{depth} pixels");
    }

    for (mode, grey) in [("rgb", [&COLOUR[..], &["Behind", "Clear"]].concat()), ("lab", vec![])] {
        let mut app = pencil_document(mode, 8);
        app.run("channel.target", json!({"channel": {"alpha": 0}})).unwrap();
        assert_eq!(sorted(greyed(&app)), sorted(grey.clone()), "{mode}/8 alpha channel");
        app.run("channel.target", json!({"channel": "composite"})).unwrap();
        app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        assert_eq!(sorted(greyed(&app)), sorted(grey), "{mode}/8 Quick Mask");
    }
}
