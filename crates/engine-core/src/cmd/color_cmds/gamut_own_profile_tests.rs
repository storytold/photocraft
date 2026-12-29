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

/// Over the render cap there is no composite to judge: the mask is empty, as in another profile, not one byte per pixel.
#[test]
fn a_document_too_large_to_render_gets_an_empty_mask() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 30000, "mode": "cmyk", "background": "transparent"})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "coated-fogra39"})).unwrap();
    s.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let setup = s.color().proof(doc.id).setup;
    assert!(proofs_own_inks(&doc, &s.color().document_profile(&doc), &setup));
    assert_eq!(s.color().gamut_mask(&doc, &setup, 4.0).unwrap(), (Vec::new(), 0));
}
