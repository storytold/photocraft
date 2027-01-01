//! #30840: Gamut Warning under Protanopia-type proof view flags colours the dichromat view
//! cannot represent rather than colours a CMYK press cannot print. Deuteranopia-type was not
//! measured in #30840 and retains its existing profile-based gamut warning behavior.

use craft_cms::Builtin;
use serde_json::json;

use super::{DichromatGamut, ProofKind};
use crate::Session;
use crate::color_cmds::ColorExt;

/// An 8-bit sRGB document filled with a single flat 8-bit colour (or transparent when `alpha == 0`).
fn flat_doc(rgb: [u8; 3], alpha: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "transparent"})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    if alpha > 0.0 {
        let px = [f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, alpha];
        s.edit("paint", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::from_xywh(0, 0, 4, 4), &px);
            Ok(())
        })
        .unwrap();
    }
    s
}

/// HSV (h in degrees, s and v in 0..=1) converted to 8-bit sRGB.
fn hsv_u8(h_deg: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let h = (h_deg / 60.0).rem_euclid(6.0);
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if h < 1.0 {
        (c, x, 0.0)
    } else if h < 2.0 {
        (x, c, 0.0)
    } else if h < 3.0 {
        (0.0, c, x)
    } else if h < 4.0 {
        (0.0, x, c)
    } else if h < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [(r + m), (g + m), (b + m)].map(|ch| (ch * 255.0).round() as u8)
}

/// Whether `view.gamutWarning` flags the flat document under `proof_cmd`.
fn is_flagged(rgb: [u8; 3], proof_cmd: &str) -> bool {
    let mut s = flat_doc(rgb, 1.0);
    s.execute(proof_cmd, json!({})).unwrap();
    let r = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    let count = r["outOfGamut"].as_u64().unwrap();
    assert!(count == 0 || count == 16, "flat 4x4 patch must be all-or-nothing, got {count}");
    count == 16
}

/// Alpha channel of a `canvas_lut` (size `n`), encoding the gamut warning flags.
fn lut_flags(s: &Session, n: usize) -> Vec<u8> {
    let doc = s.active().unwrap().doc.clone();
    let lut = s.color().canvas_lut(&doc, n).unwrap().expect("gamut warning needs a canvas LUT");
    lut.as_chunks::<4>().0.iter().map(|px| px[3]).collect()
}

#[test]
fn protanopia_flags_measured_out_of_gamut_colours_and_keeps_neutrals_and_yellows() {
    const CMD: &str = "view.proofSetup.colorBlindnessProtanopia";

    let not_flagged = [
        ("yellow", [255, 255, 0]),
        ("yellow tint 75%", hsv_u8(60.0, 0.75, 1.0)),
        ("yellow tint 50%", hsv_u8(60.0, 0.50, 1.0)),
        ("yellow tint 25%", hsv_u8(60.0, 0.25, 1.0)),
        ("black", [0, 0, 0]),
        ("white", [255, 255, 255]),
        ("gray 64", [64, 64, 64]),
        ("gray 128", [128, 128, 128]),
        ("gray 192", [192, 192, 192]),
        ("hue 0 at 12.5%", hsv_u8(0.0, 0.125, 1.0)),
        ("hue 30 at 12.5%", hsv_u8(30.0, 0.125, 1.0)),
    ];
    for (name, rgb) in not_flagged {
        assert!(!is_flagged(rgb, CMD), "protanopia should NOT flag {name} ({rgb:?})");
    }

    let flagged = [
        ("red", [255, 0, 0]),
        ("green", [0, 255, 0]),
        ("blue", [0, 0, 255]),
        ("magenta", [255, 0, 255]),
        ("cyan", [0, 255, 255]),
        ("orange", [230, 120, 30]),
        ("skin", [224, 172, 140]),
        ("teal", [0, 128, 128]),
        ("hue 0 at 25%", hsv_u8(0.0, 0.25, 1.0)),
        ("hue 30 at 37.5%", hsv_u8(30.0, 0.375, 1.0)),
    ];
    for (name, rgb) in flagged {
        assert!(is_flagged(rgb, CMD), "protanopia SHOULD flag {name} ({rgb:?})");
    }

    // Transparent pixels are never flagged.
    let mut transparent = flat_doc([255, 0, 0], 0.0);
    transparent.execute(CMD, json!({})).unwrap();
    let r = transparent.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(r["outOfGamut"].as_u64(), Some(0));
}

#[test]
fn deuteranopia_keeps_existing_profile_based_gamut_warning() {
    const CMD: &str = "view.proofSetup.colorBlindnessDeuteranopia";

    assert!(DichromatGamut::for_kind(Builtin::Srgb.profile(), ProofKind::Deuteranopia, craft_cms::gamut::DEFAULT_THRESHOLD).unwrap().is_none());

    // Under Coated FOGRA39, Deuteranopia-type (unmeasured in #30840) retains the existing
    // profile-based warning: saturated yellow is flagged, skin is not, and the reply reports the
    // judged profile rather than a dichromat kind.
    let mut s_yellow = flat_doc([255, 255, 0], 1.0);
    s_yellow.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    let profile_yellow = s_yellow.execute("view.gamutWarning", json!({"on": true})).unwrap();
    s_yellow.execute(CMD, json!({})).unwrap();
    let deutan_yellow = s_yellow.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(deutan_yellow["outOfGamut"].as_u64(), Some(16), "deuteranopia should keep flagging yellow under FOGRA39");
    assert_eq!(deutan_yellow["profile"], profile_yellow["profile"]);
    assert!(deutan_yellow.get("kind").is_none());

    let mut s_skin = flat_doc([224, 172, 140], 1.0);
    s_skin.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    let profile_skin = s_skin.execute("view.gamutWarning", json!({"on": true})).unwrap();
    s_skin.execute(CMD, json!({})).unwrap();
    let deutan_skin = s_skin.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(deutan_skin["outOfGamut"].as_u64(), Some(0), "deuteranopia should keep leaving skin unflagged under FOGRA39");
    assert_eq!(deutan_skin["profile"], profile_skin["profile"]);
    assert!(deutan_skin.get("kind").is_none());
}

#[test]
fn flags_are_identical_with_proof_colors_on_or_off_and_independent_of_prior_cmyk_profile() {
    const CMD: &str = "view.proofSetup.colorBlindnessProtanopia";

    let mut s_fogra = flat_doc([224, 172, 140], 1.0);
    s_fogra.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    let profile_warning = s_fogra.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert!(profile_warning.get("profile").is_some());
    assert!(profile_warning.get("kind").is_none());
    s_fogra.execute(CMD, json!({})).unwrap();
    let on_fogra = s_fogra.execute("view.gamutWarning", json!({"on": true})).unwrap();
    let lut_on_fogra = lut_flags(&s_fogra, 9);

    // Turning Proof Colors off keeps the exact same gamut warning flags on both count and canvas LUT.
    s_fogra.execute("view.proofColors", json!({"on": false})).unwrap();
    let off_fogra = s_fogra.execute("view.gamutWarning", json!({"on": true})).unwrap();
    let lut_off_fogra = lut_flags(&s_fogra, 9);
    assert_eq!(on_fogra["outOfGamut"], off_fogra["outOfGamut"], "{CMD}: count differs with Proof Colors off");
    assert_eq!(lut_on_fogra, lut_off_fogra, "{CMD}: canvas LUT flags differ with Proof Colors off");

    // Starting from a different CMYK profile produces the exact same gamut flags.
    let mut s_coated = flat_doc([224, 172, 140], 1.0);
    s_coated.execute("view.proofSetup", json!({"profile": "coated-cmyk"})).unwrap();
    s_coated.execute(CMD, json!({})).unwrap();
    let on_coated = s_coated.execute("view.gamutWarning", json!({"on": true})).unwrap();
    let lut_on_coated = lut_flags(&s_coated, 9);
    assert_eq!(on_fogra["outOfGamut"], on_coated["outOfGamut"], "{CMD}: count depends on prior CMYK profile");
    assert_eq!(lut_on_fogra, lut_on_coated, "{CMD}: canvas LUT flags depend on prior CMYK profile");

    let kind = CMD.strip_prefix("view.proofSetup.").unwrap();
    for reply in [&on_fogra, &off_fogra, &on_coated] {
        assert_eq!(reply["kind"], kind);
        assert!(reply.get("profile").is_none());
    }
    let overridden = s_coated.execute("view.gamutWarning", json!({"on": true, "profile": "coated-fogra39"})).unwrap();
    assert_eq!(overridden, profile_warning);
    assert_eq!(s_coated.execute("view.gamutWarning", json!({"on": true})).unwrap(), on_coated);
}

#[test]
fn dichromat_mask_matches_per_pixel_check_across_parallel_threshold() {
    const LIMIT: usize = 16 * 1024;
    let samples = [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0], [1.0, 1.0, 0.0, 0.5], [0.0, 0.0, 1.0, 1.0], [0.5, 0.5, 0.5, 1.0]];
    let pixels: Vec<_> = samples.into_iter().cycle().take(LIMIT + 3).collect();
    for source in [Builtin::Srgb, Builtin::DisplayP3] {
        let check = DichromatGamut::for_kind(source.profile(), ProofKind::Protanopia, craft_cms::gamut::DEFAULT_THRESHOLD).unwrap().unwrap();
        let flags = samples.map(|[r, g, b, a]| if a > 0.0 && check.out_of_gamut(&[r, g, b]) { 255 } else { 0 });
        let expected: Vec<_> = flags.into_iter().cycle().take(pixels.len()).collect();
        for (src_len, mask_len) in [(0, 3), (3, 0), (LIMIT - 1, LIMIT - 1), (LIMIT, LIMIT), (LIMIT + 1, LIMIT + 3), (LIMIT + 3, LIMIT + 2)] {
            let mut mask = vec![7; mask_len];
            let n = src_len.min(mask_len);
            let count = check.mask_rgba(&pixels[..src_len], &mut mask);
            assert_eq!(mask[..n], expected[..n], "{source:?}, {src_len} pixels and {mask_len} mask bytes");
            assert!(mask[n..].iter().all(|&byte| byte == 7));
            assert_eq!(count, expected[..n].iter().filter(|&&byte| byte == 255).count());
        }
    }
}

#[test]
fn canvas_lut_and_gamut_mask_agree_for_both_dichromat_views() {
    // 5 intervals = step 51/255, so every LUT grid point is an exact 8-bit sRGB value.
    let n = 6;
    for cmd in ["view.proofSetup.colorBlindnessProtanopia", "view.proofSetup.colorBlindnessDeuteranopia"] {
        let mut s = flat_doc([0, 0, 0], 1.0);
        s.execute(cmd, json!({})).unwrap();
        s.execute("view.gamutWarning", json!({"on": true})).unwrap();
        let flags = lut_flags(&s, n);

        // Build a 1x(n^3) document containing every exact LUT grid colour and check mask_rgba matches LUT alpha.
        let total = n * n * n;
        let mut grid = crate::session();
        grid.execute("file.new", json!({"width": total as u32, "height": 1, "background": "transparent"})).unwrap();
        grid.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
        grid.edit("fill", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let scale = (n - 1) as f32;
            for i in 0..total {
                let rgb = [(i % n) as f32 / scale, ((i / n) % n) as f32 / scale, (i / (n * n)) as f32 / scale];
                surface.fill_rect(photocraft_geom::Rect::from_xywh(i as i32, 0, 1, 1), &[rgb[0], rgb[1], rgb[2], 1.0]);
            }
            Ok(())
        })
        .unwrap();
        grid.execute(cmd, json!({})).unwrap();
        let r = grid.execute("view.gamutWarning", json!({"on": true})).unwrap();
        let doc = grid.active().unwrap().doc.clone();
        let pv = grid.color().proof(doc.id);
        let (mask, count) = grid.color().gamut_mask(&doc, &pv.setup, pv.gamut_threshold).unwrap();

        assert_eq!(mask, flags, "{cmd}: gamut_mask must match canvas_lut alpha");
        assert_eq!(r["outOfGamut"].as_u64(), Some(count as u64));
        assert!(count > 0 && count < total, "{cmd}: expected partial flagging, got {count}/{total}");
    }
}

#[test]
fn cmyk_proofs_and_plates_keep_cmyk_gamut_warning() {
    // Under Coated FOGRA39, saturated yellow (255, 255, 0) is out of CMYK gamut, while skin (224, 172, 140) is in gamut.
    for setup_cmd in [None, Some("view.proofSetup.workingCyanPlate")] {
        let mut s_yellow = flat_doc([255, 255, 0], 1.0);
        s_yellow.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
        if let Some(cmd) = setup_cmd {
            s_yellow.execute(cmd, json!({})).unwrap();
        }
        let r_yellow = s_yellow.execute("view.gamutWarning", json!({"on": true})).unwrap();
        assert_eq!(r_yellow["outOfGamut"].as_u64(), Some(16), "CMYK {setup_cmd:?} should flag saturated yellow");

        let mut s_skin = flat_doc([224, 172, 140], 1.0);
        s_skin.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
        if let Some(cmd) = setup_cmd {
            s_skin.execute(cmd, json!({})).unwrap();
        }
        let r_skin = s_skin.execute("view.gamutWarning", json!({"on": true})).unwrap();
        assert_eq!(r_skin["outOfGamut"].as_u64(), Some(0), "CMYK {setup_cmd:?} should not flag skin");
    }
}

#[test]
fn cmyk_document_with_prior_own_profile_flags_protanopia_and_keeps_deuteranopia() {
    let mut s = flat_doc([255, 0, 0], 1.0);
    s.execute("edit.convertToProfile", json!({"profile": "coated-fogra39", "dither": false})).unwrap();
    s.execute("view.proofSetup", json!({"profile": "coated-fogra39"})).unwrap();
    let own = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(own["outOfGamut"].as_u64(), Some(0), "own CMYK profile flags nothing");

    s.execute("view.proofSetup.colorBlindnessProtanopia", json!({})).unwrap();
    let protan = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(protan["outOfGamut"].as_u64(), Some(16), "protanopia should still flag red on a CMYK document");
    assert!(lut_flags(&s, 6).contains(&255), "protanopia canvas LUT should mark out-of-gamut entries");

    s.execute("view.proofSetup.colorBlindnessDeuteranopia", json!({})).unwrap();
    let deutan = s.execute("view.gamutWarning", json!({"on": true})).unwrap();
    assert_eq!(deutan["outOfGamut"].as_u64(), Some(0), "deuteranopia should keep own-profile behavior on a CMYK document");
    assert!(!lut_flags(&s, 6).contains(&255), "deuteranopia canvas LUT should keep own-profile behavior");
}
