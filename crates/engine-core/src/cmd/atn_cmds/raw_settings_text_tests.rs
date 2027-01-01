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
        let (loaded, played) = load_and_play(&mut s, descriptor.clone());
        let unsupported = loaded["unsupported"].as_array().unwrap();
        assert_eq!(unsupported.len(), 1, "refused XMPp must appear in actions.load unsupported report: {loaded}");
        let load_reason = unsupported[0]["reason"].as_str().unwrap_or("");
        assert!(!load_reason.is_empty(), "actions.load unsupported row must carry refusal reason: {loaded}");
        let error = played["failed"]["error"].as_str().unwrap_or("");
        assert!(!error.is_empty(), "step with unsupported settings must not pass as complete: {played}");
        for name in *expected_names {
            assert!(load_reason.contains(name), "load reason must name `{name}`: {load_reason}");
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
fn xmpp_processing_modes_camera_profile_and_grain_seed_are_checked_in_filter_mode() {
    // Active unsupported modes/non-default profile/grain-seed must refuse naming the key and leave pixels alone.
    let refused_cases: &[(&str, &str)] = &[
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:WhiteBalance="Auto""#), "WhiteBalance"),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:WhiteBalance="Daylight""#), "WhiteBalance"),
        (&xmp_attrs(r#"crs:IncrementalTemperature="+10" crs:WhiteBalance="As Shot""#), "WhiteBalance"),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:ProcessVersion="6.7""#), "ProcessVersion"),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:CameraProfile="Adobe Monochrome""#), "CameraProfile"),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:CameraProfile="Adobe Vivid""#), "CameraProfile"),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:CameraProfile="""#), "CameraProfile"),
        (&xmp_attrs(r#"crs:Exposure2012="99""#), "Exposure2012"),
        (&xmp_attrs(r#"crs:Exposure2012="+6.00" crs:Contrast2012="10""#), "Exposure2012"),
        (
            &xmp_attrs(r#"crs:Exposure2012="+1.00" crs:ParametricShadowSplit="80" crs:ParametricMidtoneSplit="50" crs:ParametricHighlightSplit="20""#),
            "ParametricShadowSplit",
        ),
        (&xmp_attrs(r#"crs:GrainAmount="25" crs:GrainSeed="2834497962""#), "GrainSeed"),
        (&xmp_attrs(r#"crs:Exposure2012="+1.00" crs:GrainAmount="0" crs:GrainSeed="abc""#), "GrainSeed"),
    ];
    for (xmp, expected_name) in refused_cases {
        let mut s = test_session();
        let before = center_px(&s);
        let (loaded, played) = load_and_play(&mut s, v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(xmp))));
        assert_eq!(loaded["unsupported"].as_array().unwrap().len(), 1, "{xmp}: {loaded}");
        let error = played["failed"]["error"].as_str().unwrap_or("");
        assert!(error.contains(expected_name), "{xmp}: error must name `{expected_name}`: {error}");
        assert_eq!(center_px(&s), before, "{xmp}: refused step must leave pixels unchanged");
    }

    // Verified process versions, default filter profiles (Default Color / Embedded), neutral As Shot WB
    // (Temp=0, Tint=0), idle GrainSeed with GrainAmount=0, and default GrainSeed=0 with active grain all play cleanly.
    let allowed_cases: &[&str] = &[
        &xmp_attrs(r#"crs:ProcessVersion="11.0" crs:WhiteBalance="As Shot" crs:Exposure2012="+1.00""#),
        &xmp_attrs(r#"crs:ProcessVersion="15.4" crs:WhiteBalance="Custom" crs:CameraProfile="Default Color" crs:Exposure2012="+1.00""#),
        &xmp_attrs(r#"crs:ProcessVersion="15.4" crs:WhiteBalance="Custom" crs:CameraProfile="Embedded" crs:Exposure2012="+1.00""#),
        &xmp_attrs(r#"crs:Exposure2012="+1.00" crs:GrainAmount="0" crs:GrainSeed="2834497962""#),
        &xmp_attrs(r#"crs:Exposure2012="+1.00" crs:GrainAmount="25" crs:GrainSeed="0""#),
        &xmp_attrs(r#"crs:Exposure2012="+5.00" crs:ParametricShadowSplit="10" crs:ParametricMidtoneSplit="50" crs:ParametricHighlightSplit="90""#),
    ];
    for xmp in allowed_cases {
        let mut s = test_session();
        let before = center_px(&s);
        let (loaded, played) = load_and_play(&mut s, desc("null").with("XMPp", D::Text(UnicodeString::new_nul(xmp))));
        assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{xmp}: {loaded}");
        assert!(played.get("failed").is_none(), "{xmp}: {played}");
        assert!(center_px(&s)[0] > before[0] + 0.05, "{xmp}: expected exposure to brighten");
    }
}

#[test]
fn xmpp_damaged_text_and_marks_only_packets_are_refused_with_message_without_crash() {
    let truncated_with_exposure = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"/></rdf:RDF>"#
    );
    let mismatched_with_exposure = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"/></x:xmpmeta></rdf:RDF>"#
    );
    let doctype_with_exposure = format!(
        r#"<!DOCTYPE x [<!ENTITY e "1">]><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.00"/></rdf:RDF></x:xmpmeta>"#
    );
    let rating_only = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="5"/></rdf:RDF></x:xmpmeta>"#;
    let label_only = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Label="Select"/></rdf:RDF></x:xmpmeta>"#;

    let cases: Vec<(&str, Descriptor)> = vec![
        ("unclosed xml", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul("<x:xmpmeta><unclosed")))),
        ("truncated xml with valid exposure", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&truncated_with_exposure)))),
        ("mismatched tags with valid exposure", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&mismatched_with_exposure)))),
        ("doctype with valid exposure", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&doctype_with_exposure)))),
        ("rating-only packet", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(rating_only)))),
        ("label-only packet", v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(label_only)))),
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
        let (loaded, played) = load_and_play(&mut s, descriptor.clone());
        assert_eq!(loaded["unsupported"].as_array().unwrap().len(), 1, "{label}: must be reported in unsupported: {loaded}");
        let error = played["failed"]["error"].as_str().unwrap_or("");
        assert!(!error.is_empty(), "{label}: damaged XMPp must fail with a message: {played}");
        assert_eq!(center_px(&s), before, "{label}: damaged XMPp must not fall back to sibling exposure");
        // Bounded refused steps preserve their exact descriptor on save and reimport.
        let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
        let saved_bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
        let back = atn::parse(&saved_bytes).unwrap();
        assert_eq!(back.actions[0].items[0].descriptor, Some(descriptor), "{label}: descriptor must round-trip intact");
    }

    // Deeply nested XML must be refused cleanly without overflowing a small stack.
    let nested = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">{}{}</x:xmpmeta>", "<a>".repeat(20_000), "</a>".repeat(20_000));
    let nested_desc = v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&nested)));
    let mapped = std::thread::Builder::new().stack_size(512 * 1024).spawn(move || camera_raw_from(&nested_desc)).unwrap().join().unwrap();
    let Mapped::UnsupportedReason { reason } = mapped else { panic!("expected refused step") };
    assert!(reason.contains("nested"), "{reason}");
}

#[test]
fn xmpp_refused_steps_report_unsupported_when_disabled_and_preserve_localized_panel_name() {
    // Non-ASCII legacy Mac Roman / localized panel name bytes (`Filtre Camera Raw é` -> 0x8E in Mac Roman)
    // plus a disabled refused step.
    let localized_bytes = b"Filtre Camera Raw \x8e".to_vec();
    let malformed = v6_with_exposure(1.0).with("XMPp", D::Text(UnicodeString::new_nul("<x:xmpmeta><unclosed")));
    let unsupported_setting = v6_with_exposure(1.0).with("XMPp", D::Text(UnicodeString::new_nul(&xmp_attrs(r#"crs:Glow="40""#))));
    let items = vec![
        AtnItem {
            enabled: false,
            event: AtnEvent::name("Adobe Camera Raw Filter"),
            dictionary: localized_bytes.clone(),
            descriptor: Some(malformed.clone()),
            ..Default::default()
        },
        AtnItem {
            enabled: true,
            event: AtnEvent::name("Adobe Camera Raw Filter"),
            dictionary: localized_bytes.clone(),
            descriptor: Some(unsupported_setting.clone()),
            ..Default::default()
        },
    ];
    let mut s = test_session();
    let loaded = s.execute("actions.load", json!({"data": b64(&atn_bytes(items))})).unwrap();
    let unsupported = loaded["unsupported"].as_array().unwrap();
    assert_eq!(unsupported.len(), 2, "both disabled and enabled refused steps must be reported: {loaded}");
    assert_eq!(unsupported[0]["step"], 0);
    assert!(unsupported[0]["reason"].as_str().is_some_and(|r| !r.is_empty()), "step 0 must include refusal reason: {loaded}");
    assert_eq!(unsupported[1]["step"], 1);
    assert!(unsupported[1]["reason"].as_str().is_some_and(|r| r.contains("Glow")), "step 1 must report Glow in actions.load unsupported row: {loaded}");

    // Playing skips the disabled step 0 and fails at step 1 naming Glow.
    let played = s.execute("actions.play", json!({"action": "Run"})).unwrap();
    assert_eq!(played["failed"]["step"], 1, "{played}");
    assert!(played["failed"]["error"].as_str().unwrap_or("").contains("Glow"), "{played}");

    // Saving preserves the original localized dictionary bytes and descriptors verbatim.
    let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
    let back = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(back.actions[0].items[0].dictionary, localized_bytes);
    assert_eq!(back.actions[0].items[0].descriptor, Some(malformed));
    assert!(!back.actions[0].items[0].enabled);
    assert_eq!(back.actions[0].items[1].dictionary, localized_bytes);
    assert_eq!(back.actions[0].items[1].descriptor, Some(unsupported_setting));
}

#[test]
fn xmpp_at_exact_max_xmp_bytes_loads_plays_and_round_trips() {
    let prefix = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="{CRS_NS}" crs:Exposure2012="+1.25"/>"#
    );
    let suffix = "</rdf:RDF></x:xmpmeta>";
    let pad = MAX_XMP_BYTES - prefix.len() - suffix.len();
    let exact_xmp = format!("{prefix}{}{suffix}", " ".repeat(pad));
    assert_eq!(exact_xmp.len(), MAX_XMP_BYTES);

    let descriptor = v6_with_exposure(-2.0).with("XMPp", D::Text(UnicodeString::new_nul(&exact_xmp)));
    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, descriptor.clone());
    assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{loaded}");
    assert!(played.get("failed").is_none(), "{played}");
    assert!(center_px(&s)[0] > before[0] + 0.05, "exact MAX_XMP_BYTES packet must apply exposure");

    // Strict save preserves the complete descriptor (UTF-16BE + framing + sibling fields).
    let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
    assert_eq!(saved["skipped"], json!([]), "{saved}");
    let back = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(back.actions[0].items[0].descriptor, Some(descriptor));
}

#[test]
fn playable_raw_steps_save_back_under_their_recorded_panel_name() {
    let localized = b"Filtre Camera Raw \x8e".to_vec();
    let xmpp = v6_with_exposure(-2.0).with("XMPp", D::Text(UnicodeString::new_nul(&xmp_attrs(r#"crs:Exposure2012="+1.00""#))));
    let plain = v6_with_exposure(1.0);
    let items = [xmpp.clone(), plain.clone()]
        .into_iter()
        .map(|descriptor| AtnItem {
            event: AtnEvent::name("Adobe Camera Raw Filter"),
            dictionary: localized.clone(),
            descriptor: Some(descriptor),
            ..Default::default()
        })
        .chain([raw_item(v6_with_exposure(0.5))])
        .collect();
    let mut s = test_session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let loaded = s.execute("actions.load", json!({"data": b64(&atn_bytes(items))})).unwrap();
    assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{loaded}");
    let played = s.execute("actions.play", json!({"action": "Run"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");

    // The recorded name never reaches the document's Smart Filters.
    let doc = &s.active().unwrap().doc;
    let photocraft_doc::LayerContent::Smart(so) = &doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().content else {
        panic!("expected smart object");
    };
    let filter_json = serde_json::to_string(&so.smart_filters).unwrap();
    assert!(!filter_json.contains("__atnPanelName"), "{filter_json}");

    let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
    let back = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
    let items = &back.actions[0].items;
    assert_eq!(items[0].dictionary, localized);
    assert_eq!(items[0].descriptor, Some(xmpp));
    assert_eq!(items[1].dictionary, localized);
    assert_eq!(items[1].descriptor, Some(plain));
    // A step recorded under the standard name keeps it and stores no extra param.
    assert_eq!(items[2].dictionary, b"Camera Raw Filter");
    assert!(s.actions().list.actions()[0].steps[2].params.get("__atnPanelName").is_none());
}

#[test]
fn xmpp_oversized_text_and_unretainable_descriptors_handle_export_safely() {
    // 1) ASCII text exceeding MAX_XMP_BYTES (~8 MiB UTF-16BE) is refused on playback,
    //    reported in unsupported, AND still preserved verbatim on save + reimport.
    let oversized_ascii = " ".repeat(MAX_XMP_BYTES + 1);
    let ascii_desc = v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&oversized_ascii)));
    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, ascii_desc.clone());
    assert_eq!(loaded["unsupported"].as_array().unwrap().len(), 1, "{loaded}");
    let error = played["failed"]["error"].as_str().unwrap_or("");
    assert!(error.contains("too large"), "oversized XMPp must report size refusal: {played}");
    assert_eq!(center_px(&s), before, "oversized XMPp must not apply sibling exposure");
    let saved = s.execute("actions.save", json!({"action": "Run"})).unwrap();
    let saved_bytes = photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let back = atn::parse(&saved_bytes).unwrap();
    assert_eq!(back.actions[0].items[0].descriptor, Some(ascii_desc));

    // 2) Multi-byte UTF-8 whose UTF-16 length <= MAX_XMP_BYTES (~4 MiB UTF-16BE) but UTF-8 > MAX_XMP_BYTES
    //    is refused on playback and preserved on save.
    let multibyte = "é".repeat(MAX_XMP_BYTES / 2 + 1);
    assert!(multibyte.encode_utf16().count() <= MAX_XMP_BYTES);
    assert!(multibyte.len() > MAX_XMP_BYTES);
    let mb_desc = v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString::new_nul(&multibyte)));
    let mut s_mb = test_session();
    let (loaded_mb, played_mb) = load_and_play(&mut s_mb, mb_desc.clone());
    assert_eq!(loaded_mb["unsupported"].as_array().unwrap().len(), 1, "{loaded_mb}");
    assert!(played_mb["failed"]["error"].as_str().unwrap_or("").contains("too large"), "{played_mb}");
    let saved_mb = s_mb.execute("actions.save", json!({"action": "Run"})).unwrap();
    let back_mb = atn::parse(&photocraft_paint::tile::b64_decode(saved_mb["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(back_mb.actions[0].items[0].descriptor, Some(mb_desc));

    // 3) Truly huge descriptor exceeding the action descriptor retention budget (> 11 MiB):
    //    refused on playback, marked unexportable (never silently saved as descriptor: None),
    //    fails strict save explicitly, and is reported in `skipped` with `skipUnsupported: true`.
    let huge_units = super::super::convert::MAX_RETAINED_DESCRIPTOR_BYTES / 2 + 1024;
    let huge_desc = v6_with_exposure(2.0).with("XMPp", D::Text(UnicodeString(vec![b' ' as u16; huge_units])));
    let mut s_huge = test_session();
    let (loaded_huge, played_huge) = load_and_play(&mut s_huge, huge_desc);
    assert_eq!(loaded_huge["unsupported"].as_array().unwrap().len(), 1, "{loaded_huge}");
    assert!(played_huge["failed"]["error"].as_str().unwrap_or("").contains("too large"), "{played_huge}");
    assert_eq!(s_huge.actions().list.actions()[0].steps[0].params["unexportable"], json!(true));
    assert!(s_huge.actions().list.actions()[0].steps[0].params["descriptor"].is_null());

    let strict_err = s_huge.execute("actions.save", json!({"action": "Run"})).unwrap_err().to_string();
    assert!(strict_err.contains("oversized descriptor") || strict_err.contains("skipUnsupported"), "{strict_err}");

    let skipped_save = s_huge.execute("actions.save", json!({"action": "Run", "skipUnsupported": true})).unwrap();
    let skipped = skipped_save["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1, "{skipped_save}");
    assert_eq!(skipped[0]["id"], PHOTOSHOP_STEP);
    let saved_empty = atn::parse(&photocraft_paint::tile::b64_decode(skipped_save["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(saved_empty.actions[0].items.is_empty(), "unexportable step must be omitted, never written descriptorless");
}

#[test]
fn xmpp_smart_filter_playback_strips_atn_descriptor_and_xmp_metadata_from_document() {
    let xmp = xmp_attrs(r#"crs:Exposure2012="+1.00" crs:ContactInfo="alice@example.com" crs:RawFileName="SECRET_SHOOT_0042.CR3""#);
    let descriptor = v6_with_exposure(-2.0).with("XMPp", D::Text(UnicodeString::new_nul(&xmp)));

    let mut s = test_session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let (loaded, played) = load_and_play(&mut s, descriptor.clone());
    assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{loaded}");
    assert!(played.get("failed").is_none(), "{played}");

    // The action step itself still keeps __atnDescriptor so actions.save round-trips verbatim.
    let saved_atn = s.execute("actions.save", json!({"action": "Run"})).unwrap();
    let back_atn = atn::parse(&photocraft_paint::tile::b64_decode(saved_atn["data"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(back_atn.actions[0].items[0].descriptor, Some(descriptor));

    // The Smart Filter attached to the Smart Object must NOT contain __atnDescriptor or XMP metadata.
    let doc = &s.active().unwrap().doc;
    let layer_id = s.active().unwrap().active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(so) = &doc.layer(layer_id).unwrap().content else {
        panic!("expected smart object");
    };
    assert_eq!(so.smart_filters.len(), 1);
    let filter_params = &so.smart_filters[0].params;
    assert!(filter_params.get("__atnDescriptor").is_none(), "Smart Filter must not store __atnDescriptor: {filter_params}");
    let filter_json = serde_json::to_string(filter_params).unwrap();
    for secret in ["__atnDescriptor", "alice@example.com", "SECRET_SHOOT_0042.CR3"] {
        assert!(!filter_json.contains(secret), "Smart Filter params leaked `{secret}`: {filter_json}");
    }

    // Saving and reloading the `.pcraft` document also keeps the metadata absent from stored Smart Filters.
    let pcraft_bytes = photocraft_format::save_to_bytes(doc, &photocraft_format::SaveOptions::default()).unwrap();
    let reloaded = photocraft_format::load_from_bytes(&pcraft_bytes).unwrap();
    let photocraft_doc::LayerContent::Smart(reloaded_so) = &reloaded.layer(layer_id).unwrap().content else {
        panic!("expected smart object after reload");
    };
    let reloaded_json = serde_json::to_string(&reloaded_so.smart_filters).unwrap();
    for secret in ["__atnDescriptor", "alice@example.com", "SECRET_SHOOT_0042.CR3"] {
        assert!(!reloaded_json.contains(secret), "reloaded .pcraft Smart Filter leaked `{secret}`: {reloaded_json}");
    }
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

    // Plain step with an unknown key stays an unsupported Photoshop step without a reason field.
    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, v6_with_exposure(1.0).with("PerV", D::Integer(20)));
    assert_eq!(loaded["unsupported"].as_array().unwrap().len(), 1, "{loaded}");
    assert!(loaded["unsupported"][0].get("reason").is_none(), "ordinary unsupported step should not add reason: {loaded}");
    assert_eq!(played["failed"]["id"], PHOTOSHOP_STEP, "{played}");
    assert_eq!(center_px(&s), before);
}

#[test]
fn non_xmpp_unsupported_step_over_11_mib_keeps_descriptor_and_round_trips() {
    let big_len = super::super::convert::MAX_RETAINED_DESCRIPTOR_BYTES + 1024;
    let big_desc = desc("null").with("Data", D::RawData(vec![0x5Au8; big_len]));
    let item = AtnItem {
        event: AtnEvent::name("unknownThirdPartyStep"),
        dictionary: b"Third Party Step".to_vec(),
        descriptor: Some(big_desc.clone()),
        ..Default::default()
    };
    let imported = super::super::convert::import(&atn_bytes(vec![item])).unwrap();
    assert_eq!(imported.unsupported.len(), 1);
    assert!(imported.unsupported[0].reason.is_none());
    let step = &imported.actions[0].steps[0];
    assert_eq!(step.command, PHOTOSHOP_STEP);
    assert!(step.params["descriptor"].is_string(), "ordinary unsupported step must retain its descriptor");
    assert!(step.params.get("unexportable").is_none(), "ordinary unsupported step must not be marked unexportable");

    let refs: Vec<&crate::actions_cmds::Action> = imported.actions.iter().collect();
    let (saved, skipped) = super::super::convert::export("RawText", &refs, &[], false).unwrap();
    assert!(skipped.is_empty());
    let back = atn::parse(&saved).unwrap();
    assert_eq!(back.actions[0].items[0].descriptor, Some(big_desc));
}

#[test]
fn playable_xmpp_step_with_oversized_sibling_descriptor_plays_and_marks_unexportable() {
    let xmp = xmp_attrs(r#"crs:ProcessVersion="15.4" crs:CameraProfile="Default Color" crs:Exposure2012="+1.25""#);
    let pad_len = super::super::convert::MAX_RETAINED_DESCRIPTOR_BYTES + 1024;
    let huge_playable = v6_with_exposure(-2.0).with("XMPp", D::Text(UnicodeString::new_nul(&xmp))).with("Blob", D::RawData(vec![0x33u8; pad_len]));

    let mut s = test_session();
    let before = center_px(&s);
    let (loaded, played) = load_and_play(&mut s, huge_playable.clone());
    assert!(loaded["unsupported"].as_array().unwrap().is_empty(), "{loaded}");
    assert!(played.get("failed").is_none(), "{played}");
    assert!(center_px(&s)[0] > before[0] + 0.05, "playable XMPp with huge sibling must still brighten");

    let step = &s.actions().list.actions()[0].steps[0];
    assert_eq!(step.command, crate::lens_cmds::RAW);
    assert!(step.params.get(super::CAMERA_RAW_DESCRIPTOR).is_none());
    assert_eq!(step.params.get(super::CAMERA_RAW_UNEXPORTABLE), Some(&json!(true)));

    // Strict save reports the oversized descriptor rather than generic "has no Photoshop equivalent".
    let strict_err = s.execute("actions.save", json!({"action": "Run"})).unwrap_err().to_string();
    assert!(strict_err.contains("oversized descriptor"), "{strict_err}");

    // skipUnsupported omits the step and lists it in skipped.
    let skipped_save = s.execute("actions.save", json!({"action": "Run", "skipUnsupported": true})).unwrap();
    let skipped = skipped_save["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1, "{skipped_save}");
    assert_eq!(skipped[0]["id"], crate::lens_cmds::RAW);
    let saved_empty = atn::parse(&photocraft_paint::tile::b64_decode(skipped_save["data"].as_str().unwrap()).unwrap()).unwrap();
    assert!(saved_empty.actions[0].items.is_empty());

    // Playing onto a Smart Object strips __atnUnexportable from stored Smart Filter params.
    let mut s_smart = test_session();
    s_smart.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let (_, played_smart) = load_and_play(&mut s_smart, huge_playable);
    assert!(played_smart.get("failed").is_none(), "{played_smart}");
    let doc = &s_smart.active().unwrap().doc;
    let layer_id = s_smart.active().unwrap().active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(so) = &doc.layer(layer_id).unwrap().content else {
        panic!("expected smart object");
    };
    assert_eq!(so.smart_filters.len(), 1);
    assert!(so.smart_filters[0].params.get(super::CAMERA_RAW_UNEXPORTABLE).is_none(), "Smart Filter must not store __atnUnexportable");
}
