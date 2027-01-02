use super::*;
use serde_json::json;

fn inks(s: &Session) -> Vec<DuotoneInk> {
    s.active().unwrap().doc.duotone.clone().unwrap().inks
}

/// An 8-bit Duotone document whose second ink has a colour finer than 8 bits, as a PSD brings it.
fn duotone_with_fine_ink() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "depth": 8, "mode": "gray"})).unwrap();
    s.edit("inks", |doc, _| {
        doc.mode = ColorMode::Duotone;
        doc.duotone = Some(Duotone { inks: vec![DuotoneInk::new("Black", [0.0; 3]), DuotoneInk::new("Orange", [1.0, 0.3337, 0.0])], psd_raw: None });
        Ok(())
    })
    .unwrap();
    s
}

/// The Duotone Options dialog sends every row: the inks it left alone keep their exact colours (#29009).
#[test]
fn an_ink_sent_as_the_one_the_document_has_keeps_its_exact_colour() {
    let mut s = duotone_with_fine_ink();
    let own = inks(&s);
    let sent = json!([{"name": "Black", "color": "#000000"}, {"name": "Orange", "color": "#ff5500"}, {"name": "Gold", "color": "#ddaa2e"}]);
    s.execute("image.mode.duotone", json!({"type": "tritone", "inks": sent})).unwrap();
    let three = inks(&s);
    assert_eq!(three[..2], own[..], "#ff5500 is the 8-bit form of the document's orange");
    assert_ne!(three[2].color, own[1].color);
}

/// An edited colour is taken as sent, and so is a curve that differs.
#[test]
fn a_colour_or_curve_that_differs_is_taken_as_sent() {
    let mut s = duotone_with_fine_ink();
    let sent = json!([{"name": "Black", "color": "#000000", "curve": [[0, 0], [50, 70], [100, 100]]}, {"name": "Orange", "color": "#ff5600"}]);
    s.execute("image.mode.duotone", json!({"type": "duotone", "inks": sent})).unwrap();
    let after = inks(&s);
    assert_eq!(after[0].curve.len(), 3, "the edited curve");
    assert_ne!(after[1].color, [1.0, 0.3337, 0.0], "an edited colour is not put back");
}

/// On a Grayscale document the built-in inks count as the ones left alone.
#[test]
fn a_built_in_ink_sent_as_hex_keeps_its_exact_colour() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "depth": 8, "mode": "gray"})).unwrap();
    // Warm Brown is [0.62, 0.38, 0.18]; #9e612e is its 8-bit form.
    let sent = json!([{"name": "Black", "color": "#000000"}, {"name": "Warm Brown", "color": "#9e612e"}]);
    s.execute("image.mode.duotone", json!({"type": "duotone", "inks": sent})).unwrap();
    assert_eq!(inks(&s), default_inks(2));
}
