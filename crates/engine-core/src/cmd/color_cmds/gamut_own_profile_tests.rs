//! #30836: a CMYK document proofed with its own profile shows no gamut warning, on the canvas and in the count.

use super::*;

/// A document of `profile` holding black, dark grays and saturated colors, proofed in Coated FOGRA39 with the warning on.
fn proofed(profile: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 16, "background": "white"})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    s.edit("paint", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (i, c) in [[0.0, 0.0, 0.0], [0.06, 0.06, 0.06], [0.1, 0.1, 0.1], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]].into_iter().enumerate() {
            surface.fill_rect(photocraft_geom::Rect::from_xywh(i as i32 * 10, 0, 10, 16), &[c[0], c[1], c[2], 1.0]);
        }
        Ok(())
    })
    .unwrap();
    if profile != "srgb" {
        s.execute("edit.convertToProfile", json!({"profile": profile, "dither": false})).unwrap();
    }
    s.execute("view.proofSetup", json!({"profile": "coated-fogra39", "intent": "relative", "bpc": true})).unwrap();
    s
}

/// The count `view.gamutWarning` returns and how many entries of the canvas table are marked.
fn flagged(s: &mut Session) -> (u64, usize) {
    assert!(s.is_enabled("view.gamutWarning"));
    let r = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(r["on"], json!(true));
    let doc = s.active().unwrap().doc.clone();
    let lut = s.color().canvas_lut(&doc, 17).unwrap().expect("the warning needs a table");
    (r["outOfGamut"].as_u64().unwrap(), lut.as_chunks::<4>().0.iter().filter(|px| px[3] == 255).count())
}

#[test]
fn a_document_proofed_with_its_own_profile_flags_nothing() {
    let mut s = proofed("coated-fogra39");
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Cmyk);
    assert_eq!(flagged(&mut s), (0, 0));
}

#[test]
fn rgb_and_another_cmyk_profile_are_still_judged() {
    for profile in ["srgb", "coated-cmyk"] {
        let (count, marked) = flagged(&mut proofed(profile));
        assert!(count > 0 && marked > 0, "{profile}: {count} pixels, {marked} table entries");
    }
}

/// Another profile for this one count is judged, though the canvas proofs in the document's own.
#[test]
fn a_count_against_another_profile_is_still_judged() {
    let mut s = proofed("coated-fogra39");
    let r = s.execute("view.gamutWarning", json!({"on": true, "profile": "coated-cmyk"})).unwrap();
    assert!(r["outOfGamut"].as_u64().unwrap() > 0, "{r}");
}

/// The canvas keeps its table until the display signature moves, so the signature has to follow the document's profile
/// and mode, though a CMYK composite is sRGB whatever they are.
#[test]
fn the_canvas_table_follows_the_document_s_profile_and_mode() {
    let mut s = proofed("coated-fogra39");
    s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    // The signature, and whether the count and the table flag anything.
    let shown = |s: &mut Session| {
        let doc = s.active().unwrap().doc.clone();
        let (_, marked) = flagged(s);
        let setup = s.color().proof(doc.id).setup;
        let (_, count) = s.color().gamut_mask(&doc, &setup, s.color().proof(doc.id).gamut_threshold).unwrap();
        assert_eq!(count > 0, marked > 0, "{count} pixels, {marked} table entries");
        (s.color().display_signature(&doc), marked > 0)
    };
    let own = shown(&mut s);
    assert!(!own.1);
    s.execute("edit.assignProfile", json!({"profile": "coated-cmyk"})).unwrap();
    let other = shown(&mut s);
    assert!(other.1);
    assert_ne!(own.0, other.0);
    s.execute("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    let again = shown(&mut s);
    assert!(!again.1);
    assert_ne!(other.0, again.0);
    // RGB in sRGB is shown as the CMYK composite was, and is judged again.
    s.execute("image.mode.rgb", json!({"profile": "srgb"})).unwrap();
    let rgb = shown(&mut s);
    assert!(rgb.1);
    assert_ne!(again.0, rgb.0);
}

/// `working-cmyk` for one count is Color Settings' working space, as in Proof Setup, not the built-in default.
#[test]
fn a_working_space_override_counts_against_color_settings() {
    let mut s = proofed("coated-fogra39");
    s.execute("edit.colorSettings", json!({"workingCmyk": "coated-fogra39"})).unwrap();
    s.execute("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    let count = |s: &mut Session, profile: &str| s.execute("view.gamutWarning", json!({"on": true, "profile": profile})).unwrap();
    assert_eq!(count(&mut s, "working-cmyk"), count(&mut s, "coated-fogra39"));
}

/// Automation can't have the override read a working space that is a profile file, and the refused call changes nothing.
#[test]
fn automation_can_t_count_against_a_working_space_file() {
    let mut s = proofed("coated-fogra39");
    s.color_mut().settings.working_cmyk = "/nonexistent/press.icc".into();
    s.authorize = Some(|_, _| Ok(()));
    let id = s.active().unwrap().doc.id;
    let err = s.execute("view.gamutWarning", json!({"on": true, "profile": "working-cmyk"})).unwrap_err();
    assert!(err.to_string().contains("automation"), "{err}");
    assert!(!s.color().proof(id).gamut_warning);
}

/// Over the render cap there is no composite to judge: the mask is empty, as in another profile, not one byte per pixel.
#[test]
fn a_document_too_large_to_render_gets_an_empty_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 65536, "height": 65536, "mode": "cmyk", "background": "transparent"})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    s.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let setup = s.color().proof(doc.id).setup;
    assert!(proofs_own_inks(&doc, &s.color().document_profile(&doc), &setup));
    assert_eq!(s.color().gamut_mask(&doc, &setup, 4.0).unwrap(), (Vec::new(), 0));
    // The command's fraction counts the pixels too: more here than 32 bits hold.
    let r = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!((r["outOfGamut"].as_u64(), r["fraction"].as_f64()), (Some(0), Some(0.0)));
}
