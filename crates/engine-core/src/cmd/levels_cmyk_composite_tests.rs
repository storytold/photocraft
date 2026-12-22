//! #25721: the Levels layer readings of a CMYK document in the space they were measured in. The
//! reference application's CMYK working space is Coated FOGRA39, so the issue's document is a new
//! CMYK document that carries that profile, and its 50 % gray background has to separate into that
//! profile's inks to read (128,129,129) before any Levels layer is judged.
//!
//! Measured: (90,96,97) for composite input 64..255, then (35,87,95) with a second layer's Cyan
//! row at 64..255. Our separation of the gray differs from the reference application's by up to
//! 2 levels of ink, which the two stacked layers stretch to 3 levels in red;
//! `crates/compose/src/adjust/levels_cmyk_composite_tests.rs` holds the readings within 2 at the
//! reference application's own separation.

use craft_cms::Builtin;
use serde_json::json;

const LEVELS: &str = "layer.newAdjustmentLayer.levels";

/// A new CMYK/8 document with a 50 % gray background, tagged with `profile`.
fn gray_cmyk(profile: &str) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "background": "#808080", "profile": profile})).unwrap();
    s
}

/// The composite of the active document at one pixel as an 8-bit read-out shows it: whole levels.
fn reading(s: &crate::Session) -> [f32; 3] {
    let p = photocraft_compose::flatten(&s.active().unwrap().doc).px[9];
    [0, 1, 2].map(|c| (p[c] * 255.0).round())
}

fn off(got: [f32; 3], measured: [f32; 3]) -> f32 {
    got.iter().zip(measured).map(|(g, m)| (g - m).abs()).fold(0.0, f32::max)
}

#[test]
fn a_new_coated_fogra39_document_gives_the_measured_levels_layer_colours() {
    let mut s = gray_cmyk(Builtin::CoatedFogra39.id());
    let fill = reading(&s);
    assert!(off(fill, [128.0, 129.0, 129.0]) <= 2.0, "{fill:?}");
    s.execute(LEVELS, json!({"inBlack": 64})).unwrap();
    let composite = reading(&s);
    assert!(off(composite, [90.0, 96.0, 97.0]) <= 2.0, "{composite:?}");
    s.execute(LEVELS, json!({"cyan": {"inBlack": 64}})).unwrap();
    let cyan = reading(&s);
    assert!(off(cyan, [35.0, 87.0, 95.0]) <= 3.0, "{cyan:?}");
}

#[test]
fn a_new_cmyk_document_s_background_reads_as_asked_in_whichever_profile_it_carries() {
    for profile in ["working", "none", Builtin::CoatedCmyk.id(), Builtin::CoatedFogra39.id()] {
        let fill = reading(&gray_cmyk(profile));
        assert!(off(fill, [128.0; 3]) <= 2.0, "{profile}: {fill:?}");
    }
}
