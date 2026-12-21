//! Hard Proofing in `file.print` (#14126): with `proofing: "hard"` the document goes through the
//! proof profile on its way to the printer profile; Normal Printing is unchanged.

use super::*;

fn doc(background: &str) -> Document {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": background})).unwrap();
    Document::clone(&s.active().unwrap().doc)
}

/// The first pixel's samples as the print image holds them.
fn printed(background: &str, extra: Value) -> Result<Vec<u8>> {
    let mut p = json!({"colorHandling": "photocraftManages", "printerProfile": "srgb"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let (img, _) = print_image(&doc(background), &p, "file.print")?;
    Ok(img.data[..img.channels].to_vec())
}

fn distance(a: &[u8], b: &[u8]) -> u32 {
    a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(*y))).sum()
}

#[test]
fn a_colour_outside_the_proof_profile_prints_differently_than_in_normal_printing() {
    let normal = printed("#00ff00", json!({})).unwrap();
    let hard = printed("#00ff00", json!({"proofing": "hard"})).unwrap();
    assert!(distance(&normal, &hard) > 30, "the saturated green is pulled in by the CMYK proof: {normal:?} vs {hard:?}");
}

#[test]
fn simulating_paper_colour_changes_the_white_of_the_page() {
    let plain = printed("#ffffff", json!({"proofing": "hard"})).unwrap();
    let paper = printed("#ffffff", json!({"proofing": "hard", "simulatePaper": true})).unwrap();
    assert!(distance(&plain, &paper) > 0, "{plain:?} vs {paper:?}");
    assert!(paper.iter().any(|&v| v < 255), "the proof paper is not pure white: {paper:?}");
}

#[test]
fn normal_printing_is_what_it_was() {
    let default = printed("#00ff00", json!({})).unwrap();
    assert_eq!(default, printed("#00ff00", json!({"proofing": "normal"})).unwrap());
    // `simulatePaper` and `proofProfile` do nothing without Hard Proofing.
    assert_eq!(default, printed("#00ff00", json!({"simulatePaper": true, "proofProfile": "coated-cmyk"})).unwrap());
}

#[test]
fn bad_proofing_values_are_an_error() {
    assert!(printed("#00ff00", json!({"proofing": "soft"})).is_err());
    // A value that is not a string is refused, not taken as normal printing.
    for value in [json!(1), json!(true), json!(["hard"])] {
        assert!(printed("#00ff00", json!({"proofing": value})).is_err(), "{value}");
        assert!(print_image(&doc("#00ff00"), &json!({"colorHandling": "printerManages", "proofing": value}), "file.print").is_err(), "{value}");
    }
    assert!(printed("#00ff00", json!({"proofing": "hard", "proofProfile": "no-such-profile"})).is_err());
    // A proof profile that is not a name is refused, not replaced by the default proof.
    for value in [json!(123), json!(true), json!(["coated-cmyk"])] {
        assert!(printed("#00ff00", json!({"proofing": "hard", "proofProfile": value})).is_err(), "{value}");
    }
    // Hard Proofing needs a printer profile to convert to.
    for handling in ["printerManages", "noColorManagement"] {
        assert!(print_image(&doc("#00ff00"), &json!({"colorHandling": handling, "proofing": "hard"}), "file.print").is_err(), "{handling}");
    }
}

#[test]
fn transparent_pixels_show_the_proof_paper_like_a_white_page() {
    let extra = json!({"proofing": "hard", "simulatePaper": true});
    let white = printed("#ffffff", extra.clone()).unwrap();
    assert!(white.iter().any(|&v| v < 255), "the fixture's paper is not pure white: {white:?}");
    assert_eq!(printed("transparent", extra).unwrap(), white, "nothing on the page is the page's white");
}

#[test]
fn the_document_profile_is_the_destination_it_was_before_the_proof_conversion() {
    // A "document" printer profile is the RGB document's own, not the CMYK proof the document passes through.
    let mut p = json!({"colorHandling": "photocraftManages", "printerProfile": "document", "proofing": "hard"});
    let (hard, _) = print_image(&doc("#00ff00"), &p, "file.print").unwrap();
    p["proofing"] = json!("normal");
    let (normal, _) = print_image(&doc("#00ff00"), &p, "file.print").unwrap();
    assert_eq!(hard.channels, normal.channels, "the same colour model as Normal Printing");
    assert_eq!(hard.channels, 3);
}
