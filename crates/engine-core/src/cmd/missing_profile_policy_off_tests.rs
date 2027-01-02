//! With a colour mode's policy Off, an untagged file of that mode opens without asking (#30904).
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

use crate::color_cmds::ColorExt;

fn untagged(mode: ColorMode) -> Document {
    let mut doc = Document::with_background("t", Size::new(4, 4), mode, SampleType::U8, Color::rgba(0.2, 0.6, 0.9, 1.0));
    doc.icc_profile = None;
    doc
}

#[test]
fn policy_off_silences_the_missing_profile_question_for_that_mode_only() {
    let mut s = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMissing": true, "askOnMismatch": true, "policyRgb": "off", "policyCmyk": "preserve", "policyGray": "off"}))
        .unwrap();
    assert!(s.color().open_question(&untagged(ColorMode::Rgb)).is_none());
    assert!(s.color().open_question(&untagged(ColorMode::Grayscale)).is_none());
    assert_eq!(s.color().open_question(&untagged(ColorMode::Cmyk)).unwrap()["missing"], true);
    // A profile that differs from the working space is still asked about.
    let mut tagged = untagged(ColorMode::Rgb);
    tagged.icc_profile = Some(craft_cms::Builtin::DisplayP3.profile().to_bytes());
    assert_eq!(s.color().open_question(&tagged).unwrap()["action"], "discard");

    for policy in ["preserve", "convert"] {
        s.execute("edit.colorSettings", json!({"policyRgb": policy})).unwrap();
        assert_eq!(s.color().open_question(&untagged(ColorMode::Rgb)).unwrap()["missing"], true, "{policy}");
    }
}
