//! #27938: View › Proof Setup › Custom… Preserve Numbers.

use craft_cms::ColorSpace;
use photocraft_color::{ColorMode, SampleType};
use serde_json::json;

use crate::Session;
use crate::color_cmds::{ColorExt, preserve_active, preserve_numbers_label};

fn eval_rgb(t: &craft_cms::Transform, rgb: [f32; 3]) -> [f32; 3] {
    let mut out = [0.0f32; 16];
    t.eval(&rgb, &mut out).unwrap();
    [out[0], out[1], out[2]]
}

fn new_doc_with_pixel(mode: Option<&str>, depth: Option<u8>) -> Session {
    let mut s = crate::session();
    let mut params = json!({"width": 8, "height": 8});
    if let Some(d) = depth {
        params["depth"] = json!(d);
    }
    s.execute("file.new", params).unwrap();
    if let Some(cmd) = mode {
        s.execute(cmd, json!({})).unwrap();
    }
    s
}

#[test]
fn preserve_numbers_table_matches_measured_pairs() {
    // Enabled pairs.
    assert_eq!(preserve_numbers_label(ColorMode::Rgb, SampleType::U8, ColorSpace::Rgb), Some("Preserve RGB Numbers"));
    assert_eq!(preserve_numbers_label(ColorMode::Grayscale, SampleType::U8, ColorSpace::Gray), Some("Preserve Numbers"));
    assert_eq!(preserve_numbers_label(ColorMode::Grayscale, SampleType::U8, ColorSpace::Rgb), Some("Preserve RGB Numbers"));

    // Greyed / unsupported pairs (including CMYK×CMYK left out per #27938 and unmeasured modes/depths).
    for (mode, depth, space) in [
        (ColorMode::Rgb, SampleType::U8, ColorSpace::Cmyk),
        (ColorMode::Rgb, SampleType::U8, ColorSpace::Gray),
        (ColorMode::Rgb, SampleType::U8, ColorSpace::Lab),
        (ColorMode::Cmyk, SampleType::U8, ColorSpace::Cmyk),
        (ColorMode::Cmyk, SampleType::U8, ColorSpace::Rgb),
        (ColorMode::Grayscale, SampleType::U8, ColorSpace::Cmyk),
        (ColorMode::Lab, SampleType::U8, ColorSpace::Rgb),
        (ColorMode::Rgb, SampleType::U16, ColorSpace::Rgb),
        (ColorMode::Rgb, SampleType::F32, ColorSpace::Cmyk),
        (ColorMode::Rgb, SampleType::F32, ColorSpace::Rgb),
        (ColorMode::Grayscale, SampleType::U16, ColorSpace::Gray),
        (ColorMode::Grayscale, SampleType::F32, ColorSpace::Gray),
        (ColorMode::Indexed, SampleType::U8, ColorSpace::Rgb),
        (ColorMode::Bitmap, SampleType::U8, ColorSpace::Gray),
        (ColorMode::Duotone, SampleType::U8, ColorSpace::Gray),
    ] {
        assert_eq!(preserve_numbers_label(mode, depth, space), None, "expected unavailable for {mode:?} {depth:?} x {space:?}");
    }
}

#[test]
fn proof_setup_command_defaults_and_returns_preserve_numbers() {
    let mut s = new_doc_with_pixel(None, None);
    let doc_id = s.active().unwrap().doc.id;

    let res = s.execute("view.proofSetup", json!({"profile": "display-p3"})).unwrap();
    assert_eq!(res["preserveNumbers"], json!(false));
    assert!(!s.color().proof(doc_id).setup.preserve_numbers);

    let res = s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": true})).unwrap();
    assert_eq!(res["preserveNumbers"], json!(true));
    assert!(s.color().proof(doc_id).setup.preserve_numbers);
    assert!(s.color().proof(doc_id).enabled);

    // Non-boolean values must be rejected without modifying the current setup.
    let before = s.color().proof(doc_id);
    for bad in [json!("true"), json!(1)] {
        assert!(s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": bad})).is_err());
        assert_eq!(s.color().proof(doc_id), before);
    }
}

#[test]
fn proof_setup_refuses_unsupported_pairs_without_changing_current_setup() {
    let cases: &[(&str, Option<&str>, Option<u8>, &str)] = &[
        ("rgb8 x cmyk", None, Some(8), "working-cmyk"),
        ("rgb8 x gray", None, Some(8), "gray-gamma-2.2"),
        ("rgb8 x lab", None, Some(8), "lab-d50"),
        ("cmyk8 x cmyk", Some("image.mode.cmyk"), Some(8), "working-cmyk"),
        ("cmyk8 x rgb", Some("image.mode.cmyk"), Some(8), "srgb"),
        ("gray8 x cmyk", Some("image.mode.grayscale"), Some(8), "working-cmyk"),
        ("lab8 x rgb", Some("image.mode.lab"), Some(8), "srgb"),
        ("rgb16 x rgb", None, Some(16), "display-p3"),
        ("rgb32 x cmyk", None, Some(32), "working-cmyk"),
        ("rgb32 x rgb", None, Some(32), "display-p3"),
    ];

    for &(label, mode, depth, profile) in cases {
        let mut s = new_doc_with_pixel(mode, depth);
        let doc_id = s.active().unwrap().doc.id;
        s.execute("view.proofSetup", json!({"profile": "coated-cmyk", "intent": "perceptual", "bpc": false, "simulatePaper": true})).unwrap();
        let before = s.color().proof(doc_id);

        let err = s.execute("view.proofSetup", json!({"profile": profile, "preserveNumbers": true}));
        assert!(err.is_err(), "{label} must refuse preserveNumbers: true");
        assert_eq!(s.color().proof(doc_id), before, "{label} must leave current setup untouched");
    }
}

#[test]
fn rgb_preserve_numbers_changes_display_on_other_profile_and_matches_unproofed_on_own() {
    let mut s = new_doc_with_pixel(None, Some(8));
    let doc_id = s.active().unwrap().doc.id;
    let doc = s.active().unwrap().doc.clone();
    let pixels_before = photocraft_compose::render(&doc, doc.bounds()).px.clone();
    let sample = [0.8f32, 0.2, 0.2];

    // Unproofed display colour.
    let unproofed_t = s.color().display_transform(&doc).unwrap();
    let unproofed = eval_rgb(&unproofed_t, sample);

    // Proofed on Display P3 with preserveNumbers: false vs true.
    s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": false, "bpc": true})).unwrap();
    let sig_off = s.color().display_signature(&doc);
    let normal = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);

    s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": true})).unwrap();
    let sig_on = s.color().display_signature(&doc);
    let preserved = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);

    assert_ne!(sig_off, sig_on, "toggling preserveNumbers on must invalidate display_signature");
    let diff = (0..3).map(|i| (preserved[i] - normal[i]).abs()).fold(0.0f32, f32::max);
    assert!(diff > 0.02, "preserveNumbers on a different RGB profile must change screen colours (normal={normal:?}, preserved={preserved:?})");

    // Toggle back off: signature and transform must update back immediately. Both requests send the same `bpc`, so only the
    // flag differs between them.
    s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": false, "bpc": true})).unwrap();
    let sig_back = s.color().display_signature(&doc);
    let back = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);
    assert_ne!(sig_on, sig_back, "toggling preserveNumbers off must invalidate display_signature");
    let back_diff = (0..3).map(|i| (back[i] - normal[i]).abs()).fold(0.0f32, f32::max);
    assert!(back_diff < 1e-4, "toggling preserveNumbers off must restore normal proof (normal={normal:?}, back={back:?})");

    // Proofed on its own profile (sRGB): matches unproofed.
    s.execute("view.proofSetup", json!({"profile": "srgb", "preserveNumbers": true})).unwrap();
    let own = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);
    let own_diff = (0..3).map(|i| (own[i] - unproofed[i]).abs()).fold(0.0f32, f32::max);
    assert!(own_diff < 1e-4, "preserving numbers on the document's own profile must match unproofed (unproofed={unproofed:?}, own={own:?})");

    // Document pixels are never changed by proofing.
    let doc_after = &s.active().unwrap().doc;
    let pixels_after = photocraft_compose::render(doc_after, doc_after.bounds()).px.clone();
    assert_eq!(pixels_before, pixels_after, "proofing must not change document pixels");
    assert!(s.color().proof(doc_id).setup.preserve_numbers);
}

#[test]
fn grayscale_preserve_numbers_works_for_gray_and_rgb_devices() {
    let mut s = new_doc_with_pixel(Some("image.mode.grayscale"), Some(8));
    s.execute("edit.assignProfile", json!({"profile": "sgray"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let mid_gray = [0.5f32, 0.5, 0.5];

    // Grayscale 8-bit × own Gray device (sgray): matches unproofed.
    let unproofed = eval_rgb(&s.color().display_transform(&doc).unwrap(), mid_gray);
    s.execute("view.proofSetup", json!({"profile": "sgray", "preserveNumbers": true})).unwrap();
    let own = eval_rgb(&s.color().display_transform(&doc).unwrap(), mid_gray);
    let own_diff = (0..3).map(|i| (own[i] - unproofed[i]).abs()).fold(0.0f32, f32::max);
    assert!(own_diff < 1e-4, "sGray document preserving numbers on sGray must match unproofed (unproofed={unproofed:?}, own={own:?})");

    // Grayscale 8-bit × another Gray device (working-gray = Dot Gain 20%): differs from preserveNumbers: false.
    s.execute("view.proofSetup", json!({"profile": "working-gray", "preserveNumbers": false})).unwrap();
    let normal_gray = eval_rgb(&s.color().display_transform(&doc).unwrap(), mid_gray);
    s.execute("view.proofSetup", json!({"profile": "working-gray", "preserveNumbers": true})).unwrap();
    let preserved_gray = eval_rgb(&s.color().display_transform(&doc).unwrap(), mid_gray);
    let gray_diff = (0..3).map(|i| (preserved_gray[i] - normal_gray[i]).abs()).fold(0.0f32, f32::max);
    assert!(gray_diff > 0.02, "gray preserveNumbers on a different gray profile must change display (normal={normal_gray:?}, preserved={preserved_gray:?})");

    // Grayscale 8-bit × RGB device (display-p3).
    let res = s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": true})).unwrap();
    assert_eq!(res["preserveNumbers"], json!(true));
    let preserved_rgb = eval_rgb(&s.color().display_transform(&doc).unwrap(), mid_gray);
    assert!(preserved_rgb.iter().all(|c| c.is_finite()));
}

fn max_diff(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0f32, f32::max)
}

#[test]
fn converting_the_document_turns_preserve_numbers_off_on_the_canvas() {
    let sample = [0.8f32, 0.2, 0.2];
    for convert in ["image.mode.bits16", "image.mode.cmyk"] {
        let mut s = new_doc_with_pixel(None, Some(8));
        let doc_id = s.active().unwrap().doc.id;
        let doc = s.active().unwrap().doc.clone();
        s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": true})).unwrap();
        let preserved = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);
        assert!(preserve_active(&doc, &s.color().proof(doc_id).setup));
        let sig_preserved = s.color().display_signature(&doc);

        s.execute(convert, json!({})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let setup = s.color().proof(doc_id).setup;
        assert!(!preserve_active(&doc, &setup), "{convert}: a pair Preserve Numbers refuses must not keep it active");
        assert_ne!(sig_preserved, s.color().display_signature(&doc), "{convert}: the conversion must invalidate the cached display");

        // The canvas shows what the same proof without Preserve Numbers shows for this document.
        let shown = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);
        let composite = s.color().canvas_display(&doc).unwrap().source.clone();
        let normal = eval_rgb(
            &craft_cms::Transform::proof(&composite, &setup.profile, s.color().monitor_for(None).as_ref(), setup.intent, setup.bpc, setup.simulate_paper)
                .unwrap(),
            sample,
        );
        assert!(max_diff(shown, normal) < 1e-4, "{convert}: expected the normal proof (normal={normal:?}, shown={shown:?}, preserved={preserved:?})");
    }
}

#[test]
fn choosing_a_plate_proof_clears_preserve_numbers() {
    let mut s = new_doc_with_pixel(None, Some(8));
    let doc_id = s.active().unwrap().doc.id;
    s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": true})).unwrap();
    s.execute("view.proofSetup.workingCyanPlate", json!({})).unwrap();
    let setup = s.color().proof(doc_id).setup;
    assert_eq!(setup.profile.color_space, ColorSpace::Cmyk);
    assert!(!setup.preserve_numbers, "a CMYK proof profile never carries Preserve Numbers");
    let doc = s.active().unwrap().doc.clone();
    assert!(!preserve_active(&doc, &setup));
    // The channel view builds the transform for any proof kind; it must be the RGB-input proof, not a CMYK device read.
    assert_eq!(s.color().display_transform(&doc).unwrap().inputs(), 3);
}

#[test]
fn preserving_numbers_on_a_linear_profile_document_decodes_the_canvas_encoding() {
    let mut s = new_doc_with_pixel(None, Some(8));
    s.execute("edit.assignProfile", json!({"profile": "linear-srgb"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    assert!(s.color().canvas_display(&doc).unwrap().encode_srgb, "a linear RGB document reaches the canvas sRGB-encoded");
    // What the canvas texture holds for the document numbers 0.2 and 0.6.
    let texture = |linear: f32| photocraft_color::convert::linear_to_srgb(linear);
    let samples = [[0.2f32, 0.6, 0.05].map(texture), [0.8f32, 0.3, 0.5].map(texture)];
    let unproofed: Vec<_> = samples.iter().map(|v| eval_rgb(&s.color().display_transform(&doc).unwrap(), *v)).collect();

    // The document's own profile: the numbers stay what they are, so the view does not move.
    s.execute("view.proofSetup", json!({"profile": "linear-srgb", "preserveNumbers": true})).unwrap();
    for (v, plain) in samples.iter().zip(&unproofed) {
        let own = eval_rgb(&s.color().display_transform(&doc).unwrap(), *v);
        let diff = (0..3).map(|i| (own[i] - plain[i]).abs()).fold(0.0f32, f32::max);
        assert!(diff < 2e-3, "own-profile preserve must match the unproofed view (unproofed={plain:?}, own={own:?})");
    }
}

#[test]
fn preserve_numbers_stores_and_reports_the_condition_the_view_applies() {
    let mut s = new_doc_with_pixel(None, Some(8));
    let doc_id = s.active().unwrap().doc.id;
    let doc = s.active().unwrap().doc.clone();
    let sample = [0.8f32, 0.2, 0.2];
    let reply = s.execute("view.proofSetup", json!({"profile": "display-p3", "preserveNumbers": true, "bpc": false, "intent": "perceptual"})).unwrap();
    let setup = s.color().proof(doc_id).setup;
    assert!(reply.get("bpc").is_none() && reply.get("intent").is_none(), "Preserve Numbers has no intent or BPC to report: {reply}");
    assert_eq!(reply["preserveNumbers"], json!(true));
    // The view applies exactly the stored condition, the one unchecking the option gives.
    assert_eq!((setup.intent, setup.bpc), (craft_cms::Intent::RelativeColorimetric, true));
    let monitor = s.color().monitor_for(None);
    let stored = craft_cms::Transform::new(&setup.profile, monitor.as_ref(), setup.intent, setup.bpc).unwrap();
    let shown = eval_rgb(&s.color().display_transform(&doc).unwrap(), sample);
    assert!(max_diff(shown, eval_rgb(&stored, sample)) < 1e-4, "the canvas must apply the stored intent and BPC");
    // A conversion that ends Preserve Numbers leaves the normal proof with the BPC it applied, not an unchosen "off".
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert!(s.color().proof(doc_id).setup.bpc);
    let off = s.execute("view.proofSetup", json!({"profile": "display-p3"})).unwrap();
    assert_eq!((off["intent"].as_str(), off["bpc"].as_bool()), (Some("relative"), Some(true)));
}
