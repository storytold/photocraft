//! #27177: in an 8-bit Monotone document the Pencil writes the grey a Grayscale document gives its colour (30,120,200
//! gives 93), not the colour's luma (102). Duotones with more inks were not measured and keep the luma.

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

/// Colours and the level the reference application writes for them, in 8-bit Grayscale and in Monotone with black ink alike.
const MEASURED: [(&str, i32); 5] = [("#1e78c8", 93), ("#ff0000", 107), ("#00c800", 153), ("#808080", 105), ("#c81e1e", 82)];

#[test]
fn monotone_takes_the_measured_greys() {
    for (color, measured) in MEASURED {
        let got = level(Some("monotone"), color);
        assert!((got - measured).abs() <= 1, "{color}: measured {measured}, got {got}");
    }
}

#[test]
fn monotone_and_grayscale_write_the_same_grey() {
    for (color, _) in MEASURED {
        assert_eq!(level(Some("monotone"), color), level(None, color), "{color}");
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
