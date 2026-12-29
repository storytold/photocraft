//! #28762: recorded Camera Raw Filter steps carrying their whole settings file as text (`XMPp`).

use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
use photocraft_io::camera_raw_xmp::{CRS_NS, MAX_XMP_BYTES};
use serde_json::{Value, json};

use super::super::PHOTOSHOP_STEP;
use super::super::descriptors::{desc, enm};
use super::{Mapped, camera_raw_from};
use crate::actions_cmds::ActionsExt;

fn b64(bytes: &[u8]) -> String {
    photocraft_paint::tile::b64_encode(bytes)
}

fn xmp_attrs(attrs: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" {attrs}/></rdf:RDF></x:xmpmeta>"#
    )
}

fn raw_item(descriptor: Descriptor) -> AtnItem {
    AtnItem { event: AtnEvent::name("Adobe Camera Raw Filter"), dictionary: b"Camera Raw Filter".to_vec(), descriptor: Some(descriptor), ..Default::default() }
}

fn atn_bytes(items: Vec<AtnItem>) -> Vec<u8> {
    let file = AtnFile {
        name: UnicodeString::new_nul("RawText"),
        expanded: false,
        actions: vec![AtnAction { name: UnicodeString::new_nul("Run"), items, ..Default::default() }],
        warnings: vec![],
        ..Default::default()
    };
    atn::write(&file).expect("valid ATN bytes")
}

/// Verified v6 Camera Raw Filter descriptor with active slider values that must be ignored when
/// `XMPp` is present.
fn v6_with_exposure(exposure: f64) -> Descriptor {
    desc("null")
        .with("CrVe", D::Text(UnicodeString::new_nul("18.4")))
        .with("PrVN", D::Integer(6))
        .with("PrVe", D::Integer(251_920_384))
        .with("Ex12", D::Double(exposure))
}

/// Session with one 16x16 8-bit RGB pixel layer filled with mid-tone colour.
fn test_session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "patch"})).unwrap();
    s.edit("patch", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let px = photocraft_raster::from_rgba(&fmt, [0.45, 0.35, 0.25, 1.0]);
        for y in 0..16 {
            for x in 0..16 {
                surf.write_pixel(x, y, &px);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn center_px(s: &crate::Session) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(8, 8)
}

fn load_and_play(s: &mut crate::Session, descriptor: Descriptor) -> (Value, Value) {
    let loaded = s.execute("actions.load", json!({"data": b64(&atn_bytes(vec![raw_item(descriptor)]))})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Run"})).unwrap();
    (loaded, played)
}

#[test]
fn xmpp_step_plays_text_settings_and_ignores_other_step_values() {
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:crs="{CRS_NS}"
   crs:Version="18.4" crs:ProcessVersion="15.4" crs:WhiteBalance="Custom"
   crs:Exposure2012="+1.50" crs:Contrast2012="+20" crs:RedHue="-10"
   crs:PostCropVignetteStyle="3" crs:HasSettings="True">
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>128, 150</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#
    );
    // Conflicting sibling values (negative exposure, old process version, non-Custom WB,
    // unknown key) would refuse or darken the image if not ignored in favour of XMPp.
    let descriptor = desc("null")
        .with("CrVe", D::Text(UnicodeString::new_nul("18.4")))
        .with("PrVN", D::Integer(1))
        .with("PrVe", D::Integer(0))
        .with("WBal", enm("WBal", "AsSh"))
        .with("Ex12", D::Double(-3.0))
        .with("Cr12", D::Integer(-80))
        .with("PerV", D::Integer(40))
        .with("XMPp", D::Text(UnicodeString::new_nul(&xmp)));

    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, descriptor.clone());
    assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{loaded}");
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(played["ran"], 1);

    let after = center_px(&s);
    assert!(after[0] > before[0] + 0.1, "XMPp +1.50 exposure should brighten, not darken: before={before:?} after={after:?}");

    // Matches running filter.cameraRaw directly with the XMP settings alone.
    let mut direct = test_session();
    direct
        .execute(
            "filter.cameraRaw",
            json!({
                "exposure": 1.5,
                "contrast": 20,
                "calibrationHue": [-10, 0, 0],
                "vignetteStyle": "paintOverlay",
                "pointCurve": [[0, 0], [128, 150], [255, 255]],
            }),
        )
        .unwrap();
    assert_eq!(after, center_px(&direct));

    // Unedited step saves back with the exact original XMPp descriptor.
    let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
    let back = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(back.actions[0].items[0].descriptor, Some(descriptor));

    // An edited imported step must not save back the stale XMPp descriptor.
    let mut edited = s.actions().list.actions()[0].steps[0].params.clone();
    edited["exposure"] = json!(2.5);
    assert!(super::camera_raw_to("filter.cameraRaw", &edited).is_none());

    // A forged __atnDescriptor pointing to a refused XMPp step must not export as filter.cameraRaw.
    let refused = desc("null").with("XMPp", D::Text(UnicodeString::new_nul(&xmp_attrs(r#"crs:Glow="30""#))));
    let forged = json!({"__atnDescriptor": b64(&refused.to_bytes())});
    assert!(super::camera_raw_to("filter.cameraRaw", &forged).is_none());

    // An xpacket wrapper with UTF-8 BOM (as Photoshop writes in XMPp) plays identically.
    let wrapped = format!("\u{feff}<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{xmp}\n<?xpacket end=\"w\"?>");
    let mut s_wrapped = test_session();
    let (_, played_wrapped) = load_and_play(&mut s_wrapped, desc("null").with("XMPp", D::Text(UnicodeString::new_nul(&wrapped))));
    assert!(played_wrapped.get("failed").is_none(), "{played_wrapped}");
    assert_eq!(center_px(&s_wrapped), after);
}

#[test]
fn xmpp_crop_fields_are_skipped_without_failing_the_filter() {
    // Valid crop alongside Exposure2012.
    let valid_crop = xmp_attrs(
        r#"crs:Exposure2012="+1.00" crs:HasCrop="True" crs:CropTop="0.1" crs:CropLeft="0.2" crs:CropBottom="0.9" crs:CropRight="0.8" crs:CropAngle="0""#,
    );
    // Straightened / inverted crop with extra crop fields (which raw-open sidecars reject as unusable).
    let straightened_crop = xmp_attrs(
        r#"crs:Exposure2012="+1.00" crs:HasCrop="True" crs:CropTop="0.8" crs:CropLeft="0.1" crs:CropBottom="0.2" crs:CropRight="0.9" crs:CropAngle="2.5" crs:CropConstrainToWarp="1""#,
    );
    for xmp in [&valid_crop, &straightened_crop] {
        let mut s = test_session();
        let before = center_px(&s);
        let (_, played) = load_and_play(&mut s, v6_with_exposure(-2.0).with("XMPp", D::Text(UnicodeString::new_nul(xmp))));
        assert!(played.get("failed").is_none(), "{xmp}: {played}");
        let after = center_px(&s);
        assert!(after[0] > before[0] + 0.05, "exposure applied while crop skipped: before={before:?} after={after:?}");
        let bounds = s.active().unwrap().doc.bounds();
        assert_eq!((bounds.width(), bounds.height()), (16, 16), "filter must not crop the document");
    }

    // Crop-only XMPp plays as a no-op and still ignores sibling sliders.
    let crop_only = xmp_attrs(r#"crs:HasCrop="True" crs:CropTop="0.1" crs:CropBottom="0.9""#);
    let mut s = test_session();
    let before = center_px(&s);
    let (_, played) = load_and_play(&mut s, v6_with_exposure(-2.0).with("XMPp", D::Text(UnicodeString::new_nul(&crop_only))));
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(center_px(&s), before, "crop-only XMPp must ignore sibling exposure and leave pixels unchanged");

    // Raw sidecar `load` still reads valid crops and reports straightened/unusable ones.
    let mut raw_params = photocraft_algo::camera_raw::CameraRaw::default();
    let sidecar_valid = photocraft_io::camera_raw_xmp::load(&mut raw_params, valid_crop.as_bytes()).unwrap();
    assert!(sidecar_valid.crop.is_some());
    let sidecar_bad = photocraft_io::camera_raw_xmp::load(&mut raw_params, straightened_crop.as_bytes()).unwrap();
    assert!(sidecar_bad.ignored.iter().any(|k| k == "CropAngle"), "{sidecar_bad:?}");
}

#[test]
fn xmpp_neutral_unsupported_settings_play_without_refusal() {
    let xmp = xmp_attrs(
        r#"crs:Exposure2012="+1.00" crs:Glow="0" crs:GlowRange="50" crs:GlowSpread="80" crs:ColorNoiseReduction="0" crs:ColorNoiseReductionSmoothness="80" crs:LensProfileEnable="0" crs:PerspectiveScale="100" crs:CurveRefineSaturation="100""#,
    );
    let mut s = test_session();
    let before = center_px(&s);
    let (_, played) = load_and_play(&mut s, desc("null").with("XMPp", D::Text(UnicodeString::new_nul(&xmp))));
    assert!(played.get("failed").is_none(), "{played}");
    assert!(center_px(&s)[0] > before[0] + 0.05);
}

#[test]
fn xmpp_active_unsupported_settings_fail_with_names_and_leave_pixels_unchanged() {
    let cases: &[(&str, &[&str])] = &[
        (
            &xmp_attrs(r#"crs:Exposure2012="+1.00" crs:VignetteAmount="-20" crs:Glow="30" crs:PerspectiveVertical="20""#),
            &["VignetteAmount", "Glow", "PerspectiveVertical"],
        ),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:Contrast2012="abc""#), &["Contrast2012"]),
        (
            &format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"><crs:MaskGroupBasedCorrections><rdf:Seq><rdf:li rdf:parseType="Resource"><crs:What>Mask/Gradient</crs:What></rdf:li></rdf:Seq></crs:MaskGroupBasedCorrections></rdf:Description></rdf:RDF></x:xmpmeta>"#
            ),
            &["MaskGroupBasedCorrections"],
        ),
    ];

    for (xmp, expected_names) in cases {
        let descriptor = v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(xmp)));
        let mut s = test_session();
        let before = center_px(&s);
        let (_, played) = load_and_play(&mut s, descriptor.clone());
        let error = played["failed"]["error"].as_str().unwrap_or("");
        assert!(!error.is_empty(), "step with unsupported settings must not pass as complete: {played}");
        for name in *expected_names {
            assert!(error.contains(name), "error must name `{name}`: {error}");
        }
        assert_eq!(center_px(&s), before, "refused step must leave pixels unchanged");

        // Saving back keeps the recorded Adobe Camera Raw Filter descriptor intact.
        let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
        let back = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(back.actions[0].items[0].event, AtnEvent::name("Adobe Camera Raw Filter"));
        assert_eq!(back.actions[0].items[0].dictionary, b"Camera Raw Filter");
        assert_eq!(back.actions[0].items[0].descriptor, Some(descriptor));
    }
}

#[test]
fn xmpp_damaged_text_is_refused_with_message_without_crash() {
    let cases: Vec<(&str, Descriptor)> = vec![
        ("unclosed xml", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul("<x:xmpmeta><unclosed")))),
        ("plain text", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul("not a settings file")))),
        ("empty text", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul("")))),
        ("no crs settings", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"/>"#)))),
        ("doctype", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(r#"<?xml version="1.0"?><!DOCTYPE a [<!ENTITY e "x">]><a>&e;</a>"#)))),
        ("non-text XMPp", v6_with_exposure(2.0).with("XMPp", D::Integer(42))),
        ("unpaired surrogate", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString(vec![0xD800])))),
        ("interior nul", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString(vec![b'<' as u16, 0, b'x' as u16])))),
        (
            "duplicate XMPp",
            v6_with_exposure(2.0)
                .with("XMPp", D::Text(UnicodeString::new_nul(&xmp_attrs(r#"crs:Exposure2012="+1.00""#))))
                .with("XMPp", D::Text(UnicodeString::new_nul(&xmp_attrs(r#"crs:Exposure2012="-1.00""#)))),
        ),
    ];

    for (label, descriptor) in cases {
        let mut s = test_session();
        let before = center_px(&s);
        let (_, played) = load_and_play(&mut s, descriptor);
        let error = played["failed"]["error"].as_str().unwrap_or("");
        assert!(!error.is_empty(), "{label}: damaged XMPp must fail with a message: {played}");
        assert_eq!(center_px(&s), before, "{label}: damaged XMPp must not fall back to sibling exposure");
    }

    // Deeply nested XML must be refused cleanly without overflowing a small stack.
    let nested = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">{}{}</x:xmpmeta>", "<a>".repeat(20_000), "</a>".repeat(20_000));
    let nested_desc = v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&nested)));
    let mapped = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || camera_raw_from(&nested_desc)).unwrap().join().unwrap();
    let Mapped::Steps(steps) = mapped else { panic!("expected refused step") };
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].0, PHOTOSHOP_STEP);
    assert!(steps[0].1["name"].as_str().is_some_and(|n| n.contains("nested")), "{}", steps[0].1);
}

#[test]
fn xmpp_very_large_text_is_refused_with_message_without_crash() {
    // 1) ASCII text exceeding MAX_XMP_BYTES through full ATN import + playback.
    let oversized_ascii = " ".repeat(MAX_XMP_BYTES + 1);
    let mut s = test_session();
    let before = center_px(&s);
    let (_, played) = load_and_play(&mut s, v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&oversized_ascii))));
    let error = played["failed"]["error"].as_str().unwrap_or("");
    assert!(error.contains("too large"), "oversized XMPp must report size refusal: {played}");
    assert_eq!(center_px(&s), before, "oversized XMPp must not apply sibling exposure");

    // 2) Multi-byte UTF-8 whose UTF-16 length is <= MAX_XMP_BYTES but UTF-8 byte length exceeds it.
    let multibyte = "é".repeat(MAX_XMP_BYTES / 2 + 1);
    assert!(multibyte.encode_utf16().count() <= MAX_XMP_BYTES);
    assert!(multibyte.len() > MAX_XMP_BYTES);
    let mapped = camera_raw_from(&v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&multibyte))));
    let Mapped::Steps(steps) = mapped else { panic!("expected refused step") };
    assert_eq!(steps[0].0, PHOTOSHOP_STEP);
    assert!(steps[0].1["name"].as_str().is_some_and(|n| n.contains("too large")), "{}", steps[0].1);

    // 3) Oversized trailing-NUL UTF-16 buffer must be rejected without encoding the descriptor.
    let nuls = UnicodeString(vec![0u16; MAX_XMP_BYTES + 100]);
    let mapped = camera_raw_from(&v6_with_exposure(2.0).with("XMPp", D::Text(nuls)));
    let Mapped::Steps(steps) = mapped else { panic!("expected refused step") };
    assert_eq!(steps[0].0, PHOTOSHOP_STEP);
    assert!(steps[0].1["name"].as_str().is_some_and(|n| n.contains("too large")), "{}", steps[0].1);
    assert!(steps[0].1.get("descriptor").is_none(), "oversized refusal must not clone the giant descriptor");
}

#[test]
fn steps_without_xmpp_play_as_today() {
    // Plain verified step plays with its slider values.
    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, v6_with_exposure(1.0));
    assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{loaded}");
    assert!(played.get("failed").is_none(), "{played}");
    assert!(center_px(&s)[0] > before[0] + 0.05);

    // Plain step with an unknown key stays an unsupported Photoshop step.
    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, v6_with_exposure(1.0).with("PerV", D::Integer(20)));
    assert_eq!(loaded["unsupported"].as_array().unwrap().len(), 1, "{loaded}");
    assert_eq!(played["failed"]["id"], PHOTOSHOP_STEP, "{played}");
    assert_eq!(center_px(&s), before);
}
