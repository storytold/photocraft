//! #27177: in an 8-bit Monotone document the Pencil writes the grey a Grayscale document gives its colour (30,120,200
//! gives 93), not the colour's luma (102). Other colours in Monotone and Duotones with more inks were not measured and
//! keep the luma.

use serde_json::json;

use crate::Session;

/// The level (0..=255) a Pencil dab in `color` writes into a mid-grey 8-bit document: Grayscale, or a Duotone of `kind`.
fn level(kind: Option<&str>, color: &str) -> i32 {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
    if let Some(kind) = kind {
        s.execute("image.mode.duotone", json!({"type": kind})).unwrap();
    }
    s.execute("paint.pencil", json!({"points": [[20, 15]], "size": 9, "color": color})).unwrap();
    let st = s.active().unwrap();
    let surface = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap().surface().unwrap();
    (surface.rgba(20, 15)[0] * 255.0).round() as i32
}

#[test]
fn monotone_takes_the_measured_grey() {
    let got = level(Some("monotone"), "#1e78c8");
    assert!((got - 93).abs() <= 1, "measured 93, got {got}");
}

#[test]
fn monotone_and_grayscale_write_the_same_grey() {
    // The measured colour, and black and white, which are the same with or without the conversion.
    for color in ["#1e78c8", "#000000", "#ffffff"] {
        assert_eq!(level(Some("monotone"), color), level(None, color), "{color}");
    }
}

#[test]
fn unmeasured_colours_in_monotone_keep_the_luma() {
    for color in ["#ff0000", "#00c800", "#808080", "#c81e1e"] {
        assert_eq!(level(Some("monotone"), color), level(Some("duotone"), color), "{color}");
    }
}

#[test]
fn black_and_white_stay_exact_in_monotone() {
    assert_eq!((level(Some("monotone"), "#000000"), level(Some("monotone"), "#ffffff")), (0, 255));
}

#[test]
fn a_duotone_with_two_inks_keeps_the_luma() {
    assert_eq!(level(Some("duotone"), "#1e78c8"), 102);
}
