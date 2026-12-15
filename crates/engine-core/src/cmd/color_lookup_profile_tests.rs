//! Original ICC fixtures generated with craft-cms. The 2³ tables reduce one channel so applying a
//! real profile differs from copying the source pixels, even at 8 bits.

use craft_cms::{Builtin, ProfileClass};

#[path = "color_lookup_profile_fixture.rs"]
mod profile_fixture;
use craft_cms as cms;
use profile_fixture::{expected, fixture};

use super::*;

const IMAGE: &str = "image.adjustments.colorLookup";
const LAYER: &str = "layer.newAdjustmentLayer.colorLookup";

fn rgb_doc(depth: i32) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 4, "height": 3, "mode": "rgb", "depth": depth, "background": "#a36c39"})).unwrap();
    session
}

fn sample(session: &Session) -> [f32; 4] {
    session.active().unwrap().doc.layers[0].surface().unwrap().rgba(1, 1)
}

fn params(key: &str, icc: &[u8]) -> Value {
    json!({key: {"data": photocraft_paint::tile::b64_encode(icc)}, "fileName": "fixture.icc"})
}

#[test]
fn icc_lookup_matches_craft_cms_at_8_and_16_bits() {
    for (key, class) in [("abstract", ProfileClass::Abstract), ("deviceLink", ProfileClass::DeviceLink)] {
        let icc = fixture(class);
        for (depth, unit) in [(8, 1.0 / 255.0), (16, 1.0 / 65535.0)] {
            let mut session = rgb_doc(depth);
            let before = sample(&session);
            let want = expected(&icc, [before[0], before[1], before[2]]);
            session.execute(IMAGE, params(key, &icc)).unwrap();
            let out = sample(&session);
            assert_ne!(out, before);
            for (got, want) in out[..3].iter().zip(want) {
                assert!((got - want).abs() <= unit, "{key} {depth} bit: {out:?}, channel expected {want}");
            }
            assert_eq!(out[3], before[3]);
        }
    }
}

#[test]
fn invalid_lookup_profiles_leave_pixels_and_history_untouched() {
    let mut session = rgb_doc(8);
    let before = sample(&session);
    let history = session.active().unwrap().history.past_len();
    let display = Builtin::Srgb.profile().to_bytes();
    let link = fixture(ProfileClass::DeviceLink);
    for (request, message) in [
        (params("abstract", &display), "not an abstract profile"),
        (params("deviceLink", &display), "not a device link profile"),
        (json!({"abstract": false}), "`abstract` must be a string"),
        (json!({"abstract": {"data": ""}}), "nonempty base64"),
        (json!({"deviceLink": {"data": "!!"}}), "not valid base64"),
        (params("deviceLink", &link[..64]), "ICC"),
        (json!({"abstract": {"data": ""}, "deviceLink": {"data": ""}}), "one Color Lookup source"),
        (json!({"lut": "warm", "deviceLink": {"data": ""}}), "one Color Lookup source"),
    ] {
        let error = session.execute(IMAGE, request).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
        assert_eq!(sample(&session), before);
        assert_eq!(session.active().unwrap().history.past_len(), history);
    }
}

#[test]
fn color_lookup_adjustment_retains_its_profile_in_psd_and_native_format() {
    let mut session = rgb_doc(8);
    let icc = fixture(ProfileClass::DeviceLink);
    session.execute(LAYER, params("deviceLink", &icc)).unwrap();
    let doc = &session.active().unwrap().doc;
    let lookup = |doc: &Document| {
        doc.walk()
            .into_iter()
            .find_map(|(_, _, layer)| match &layer.content {
                LayerContent::Adjustment(Adjustment::ColorLookup { source: Some(source), .. }) => Some(source.bytes.clone()),
                _ => None,
            })
            .unwrap()
    };
    let native = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let decoded = photocraft_format::load_from_bytes(&native).unwrap();
    assert_eq!(&*lookup(&decoded), &icc);
    let psd = photocraft_io::export(doc, "psd", &Default::default()).unwrap().bytes;
    let decoded = photocraft_io::import("profile.psd", &psd).unwrap().document;
    assert_eq!(&*lookup(&decoded), &icc);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_color_lookup_smart_filter_embeds_the_selected_file() {
    let mut session = rgb_doc(8);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("generated.icc");
    let bytes = fixture(ProfileClass::DeviceLink);
    std::fs::write(&path, &bytes).unwrap();
    session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    session.execute(IMAGE, json!({"deviceLink": path})).unwrap();
    std::fs::remove_file(path).unwrap();
    let state = session.active().unwrap();
    let LayerContent::Smart(smart) = &state.doc.layer(state.active_layer.unwrap()).unwrap().content else { panic!("expected a smart object") };
    let params = &smart.smart_filters[0].params;
    assert_eq!(params["deviceLink"]["data"], json!(photocraft_paint::tile::b64_encode(&bytes)));
    assert!(lookup_from_params(params, None).is_ok());
    // Exercise the document replay boundary itself with only the legitimate embedded record.
    let original = rgb_doc(8);
    let original = original.active().unwrap().doc.layers[0].surface().unwrap();
    let input = original.rgba(1, 1);
    let replay = adjust_as_filter("colorLookup", params, original, None).unwrap().unwrap();
    let got = replay.rgba(1, 1);
    let want = expected(&bytes, [input[0], input[1], input[2]]);
    assert_ne!(got, input);
    assert!(got[..3].iter().zip(want).all(|(got, want)| (got - want).abs() <= 1.0 / 255.0));
    assert_eq!(got[3], input[3]);
}
