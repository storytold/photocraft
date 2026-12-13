//! Original ICC fixtures generated with craft-cms. The 2³ tables reduce one channel so applying a
//! real profile differs from copying the source pixels, even at 8 bits.

use craft_cms::pipeline::{Pipeline, Stage};
use craft_cms::profile::{Lut, LutKind};
use craft_cms::{Builtin, Clut, ColorSpace, Curve, Intent, Pcs, Profile, ProfileClass};

use super::*;

const IMAGE: &str = "image.adjustments.colorLookup";
const LAYER: &str = "layer.newAdjustmentLayer.colorLookup";

fn fixture(class: ProfileClass) -> Vec<u8> {
    let mut profile = Builtin::Srgb.profile().clone();
    profile.class = class;
    profile.color_space = if class == ProfileClass::Abstract { ColorSpace::Xyz } else { ColorSpace::Rgb };
    profile.pcs = Pcs::Xyz;
    profile.matrix = None;
    profile.trc = None;
    let grid = Clut::sample(vec![2; 3], 3, |input, out| {
        out.copy_from_slice(&[input[0] * 0.6, input[1], input[2]]);
    })
    .unwrap();
    profile.a2b = [
        Some(Lut {
            kind: LutKind::Ab,
            inputs: 3,
            outputs: 3,
            stages: vec![Stage::Curves(vec![Curve::Identity; 3]), Stage::Clut(grid), Stage::Curves(vec![Curve::Identity; 3])],
        }),
        None,
        None,
    ];
    let mut bytes = profile.with_encoded_bytes().to_bytes().to_vec();
    if class == ProfileClass::DeviceLink {
        // ICC.1 §7.2.7: for a device link, this field names the output device space.
        bytes[20..24].copy_from_slice(b"RGB ");
        let id = craft_cms::profile_id(&bytes).unwrap();
        bytes[84..100].copy_from_slice(&id);
    }
    bytes
}

fn expected(bytes: &[u8], rgb: [f32; 3]) -> [f32; 3] {
    let profile = Profile::parse(bytes).unwrap();
    let srgb = Builtin::Srgb.profile();
    let mut out = [0.0; 3];
    let lut = profile.a2b[0].as_ref().unwrap();
    let encoded = Pipeline::new(3, lut.stages.clone()).unwrap();
    if profile.class == ProfileClass::DeviceLink {
        encoded.eval(&rgb, &mut out).unwrap();
    } else {
        let (mut to_xyz, _) = srgb.device_to_pcs(Intent::RelativeColorimetric).unwrap();
        to_xyz.push(Stage::EncodeXyz);
        let mut pcs = [0.0; 3];
        Pipeline::new(3, to_xyz).unwrap().eval(&rgb, &mut pcs).unwrap();
        let mut filtered = [0.0; 3];
        encoded.eval(&pcs, &mut filtered).unwrap();
        let (from_xyz, _) = srgb.pcs_to_device(Intent::RelativeColorimetric).unwrap();
        let stages = std::iter::once(Stage::DecodeXyz).chain(from_xyz).collect();
        Pipeline::new(3, stages).unwrap().eval(&filtered, &mut out).unwrap();
    }
    out.map(|v| v.clamp(0.0, 1.0))
}

fn rgb_doc(depth: i32) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 4, "height": 3, "mode": "rgb", "depth": depth})).unwrap();
    session.execute("edit.fill", json!({"color": "#a36c39"})).unwrap();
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
        (json!({"abstract": false}), "Give one ICC file path"),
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
}
