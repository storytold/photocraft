//! Recorded Camera Raw Filter steps with older process versions (#28763).
//!
//! Process versions 3 (2012, `PrVe = 101_122_048`) and 4 (`PrVe = 167_772_160`) share today's
//! tone sliders and play through `filter.cameraRaw`. Process versions 1 (2003) and 2 (2010) use
//! legacy tone controls and stay unplayable `actions.photoshopStep` steps with a reason naming
//! the version, preserved byte-for-byte on `actions.save`. Process versions 5 and 6 keep their
//! existing behaviour.

use super::{AtnAction, AtnEvent, AtnFile, AtnItem, D, Descriptor, PHOTOSHOP_STEP, UnicodeString, atn, desc, enm, import, json};
use crate::actions_cmds::ActionsExt;

const PV1_VE: i32 = 83_886_080; // 5.0 (2003)
const PV2_VE: i32 = 84_344_832; // 5.7 (2010)
const PV3_VE: i32 = 101_122_048; // 6.7 (2012)
const PV4_VE: i32 = 167_772_160; // 10.0
const PV5_VE: i32 = 184_549_376; // 11.0
const PV6_VE: i32 = 251_920_384; // 15.4

fn raw_desc(prvn: i32, prve: i32) -> Descriptor {
    desc("null").with("CrVe", D::Text(UnicodeString::new_nul("16.1.1"))).with("PrVN", D::Integer(prvn)).with("PrVe", D::Integer(prve))
}

fn raw_item(descriptor: Descriptor) -> AtnItem {
    AtnItem { event: AtnEvent::name("Adobe Camera Raw Filter"), dictionary: b"Camera Raw Filter".to_vec(), descriptor: Some(descriptor), ..Default::default() }
}

fn atn_bytes(items: Vec<AtnItem>) -> Vec<u8> {
    let file = AtnFile {
        name: UnicodeString::new_nul("RawOldVersions"),
        expanded: false,
        actions: vec![AtnAction { name: UnicodeString::new_nul("Develop"), items, ..Default::default() }],
        warnings: vec![],
        ..Default::default()
    };
    atn::write(&file).unwrap()
}

fn b64(bytes: &[u8]) -> String {
    photocraft_paint::tile::b64_encode(bytes)
}

fn mid_grey_session() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let grey = 128.0 / 255.0;
    s.edit("fill", |doc, active| {
        let surf = doc.layer_mut(active.ok_or(crate::EngineError::NoDocument)?).and_then(|l| l.surface_mut()).ok_or(crate::EngineError::NoDocument)?;
        for y in 0..8 {
            for x in 0..8 {
                surf.write_pixel(x, y, &[grey, grey, grey, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn center_rgb(s: &crate::Session) -> [u8; 3] {
    let doc = &s.active().unwrap().doc;
    let layer = &doc.layers[0];
    let surf = layer.surface().unwrap();
    let px = surf.rgba(4, 4);
    [(px[0] * 255.0).round() as u8, (px[1] * 255.0).round() as u8, (px[2] * 255.0).round() as u8]
}

#[test]
fn process_versions_3_and_4_import_play_and_roundtrip_with_todays_sliders() {
    let with_sliders = |prvn: i32, prve: i32| {
        raw_desc(prvn, prve)
            .with("WBal", enm("WBal", "Cst "))
            .with("Temp", D::Integer(8))
            .with("Ex12", D::Double(0.75))
            .with("Cr12", D::Integer(15))
            .with("Hi12", D::Integer(-20))
            .with("Sh12", D::Integer(25))
            .with("Wh12", D::Integer(10))
            .with("Bk12", D::Integer(-10))
            .with("Cl12", D::Integer(12))
            .with("Vibr", D::Integer(10))
    };

    // Measure reference output from PV 5 with the exact same sliders.
    let mut ref_session = mid_grey_session();
    ref_session.execute("actions.load", json!({"data": b64(&atn_bytes(vec![raw_item(with_sliders(5, PV5_VE))]))})).unwrap();
    let ref_play = ref_session.execute("actions.play", json!({"action": "Develop"})).unwrap();
    assert!(ref_play.get("failed").is_none(), "{ref_play}");
    let ref_rgb = center_rgb(&ref_session);
    assert_ne!(ref_rgb, [128, 128, 128], "exposure +0.75 must visibly brighten mid-grey");

    for (prvn, prve) in [(3, PV3_VE), (4, PV4_VE)] {
        let recorded = with_sliders(prvn, prve);
        let mut s = mid_grey_session();
        let loaded = s.execute("actions.load", json!({"data": b64(&atn_bytes(vec![raw_item(recorded.clone())]))})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "PV {prvn}: {loaded}");

        let step = &s.actions().list.actions()[0].steps[0];
        assert_eq!(step.command, "filter.cameraRaw", "PV {prvn}");
        assert_eq!(step.params["exposure"], json!(0.75), "PV {prvn}");
        assert_eq!(step.params["contrast"], json!(15), "PV {prvn}");
        assert_eq!(step.params["highlights"], json!(-20), "PV {prvn}");
        assert_eq!(step.params["shadows"], json!(25), "PV {prvn}");
        assert_eq!(step.params["whites"], json!(10), "PV {prvn}");
        assert_eq!(step.params["blacks"], json!(-10), "PV {prvn}");
        assert_eq!(step.params["clarity"], json!(12), "PV {prvn}");

        // Playback produces the exact same pixels as PV 5 with today's sliders.
        let played = s.execute("actions.play", json!({"action": "Develop"})).unwrap();
        assert!(played.get("failed").is_none(), "PV {prvn}: {played}");
        assert_eq!(center_rgb(&s), ref_rgb, "PV {prvn} playback must match PV 5");

        // Save Actions writes the original PV 3/4 descriptor back unchanged.
        let saved = s.execute("actions.save", json!({"action": "Develop"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "PV {prvn}: {saved}");
        let parsed = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(parsed.actions[0].items[0].descriptor, Some(recorded), "PV {prvn} round-trip");
    }
}

#[test]
fn process_versions_1_and_2_stay_unplayable_with_reason_naming_version() {
    let cases = [
        (1, raw_desc(1, PV1_VE).with("Exp ", D::Double(1.0)).with("Brgh", D::Integer(50)), "process version 1"),
        (2, raw_desc(2, PV2_VE).with("Exp ", D::Double(1.0)).with("Fill", D::Integer(50)), "process version 2"),
        // Also without PrVe header: still identifies the legacy version cleanly.
        (1, desc("null").with("CrVe", D::Text(UnicodeString::new_nul("6.7"))).with("PrVN", D::Integer(1)).with("Exp ", D::Double(1.0)), "process version 1"),
        (2, desc("null").with("CrVe", D::Text(UnicodeString::new_nul("6.7"))).with("PrVN", D::Integer(2)).with("Brgh", D::Integer(50)), "process version 2"),
    ];

    for (ver, recorded, expected_phrase) in cases {
        let mut s = mid_grey_session();
        let loaded = s.execute("actions.load", json!({"data": b64(&atn_bytes(vec![raw_item(recorded.clone())]))})).unwrap();

        // Kept as unplayable Photoshop step and reported in `unsupported` with a reason naming the version.
        assert_eq!(s.actions().list.actions()[0].steps[0].command, PHOTOSHOP_STEP, "PV {ver}");
        let unsupported = loaded["unsupported"].as_array().unwrap();
        assert_eq!(unsupported.len(), 1, "PV {ver}: {loaded}");
        let load_reason = unsupported[0]["reason"].as_str().unwrap_or("");
        assert!(load_reason.contains(expected_phrase), "PV {ver} load reason missing {expected_phrase:?}: {load_reason:?}");

        // Playing fails with an error naming the version and leaves pixels untouched.
        let played = s.execute("actions.play", json!({"action": "Develop"})).unwrap();
        let play_err = played["failed"]["error"].as_str().unwrap_or("");
        assert!(play_err.contains(expected_phrase), "PV {ver} play error missing {expected_phrase:?}: {play_err:?}");
        assert_eq!(center_rgb(&s), [128, 128, 128], "PV {ver} must not modify pixels");

        // Save Actions preserves the recorded descriptor byte-for-byte.
        let saved = s.execute("actions.save", json!({"action": "Develop"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "PV {ver}: {saved}");
        let parsed = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(parsed.actions[0].items[0].descriptor, Some(recorded), "PV {ver} round-trip");
    }
}

#[test]
fn unknown_and_mismatched_process_versions_stay_unplayable() {
    // Out-of-range integer versions report a reason naming the version.
    for bad_ver in [0, 7, -1] {
        let d = raw_desc(bad_ver, 123).with("Ex12", D::Double(0.5));
        let imp = import(&atn_bytes(vec![raw_item(d)])).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "PrVN={bad_ver}");
        assert_eq!(imp.unsupported.len(), 1, "PrVN={bad_ver}");
        let reason = imp.unsupported[0].reason.as_deref().unwrap_or("");
        assert!(reason.contains(&format!("process version {bad_ver}")), "PrVN={bad_ver} reason: {reason:?}");
    }

    // Versions outside the 32-bit range keep their full value in the reason.
    for bad_ver in [2_147_483_648_i64, -2_147_483_649, 5_000_000_000, 9_007_199_254_740_993, i64::MAX, i64::MIN] {
        let d = desc("null")
            .with("CrVe", D::Text(UnicodeString::new_nul("16.1.1")))
            .with("PrVN", D::LargeInteger(bad_ver))
            .with("PrVe", D::Integer(123))
            .with("Ex12", D::Double(0.5));
        let imp = import(&atn_bytes(vec![raw_item(d)])).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "PrVN={bad_ver}");
        assert_eq!(imp.unsupported.len(), 1, "PrVN={bad_ver}");
        let reason = imp.unsupported[0].reason.as_deref().unwrap_or("");
        assert!(reason.contains(&format!("process version {bad_ver} ")), "PrVN={bad_ver} reason: {reason:?}");
    }

    // Mismatched (PrVN, PrVe) pairs, missing CrVe, or PV 3/4 with unsupported keys stay unplayable.
    let rejected = [
        raw_desc(3, PV5_VE).with("Ex12", D::Double(0.5)),
        raw_desc(4, PV5_VE).with("Ex12", D::Double(0.5)),
        raw_desc(6, PV5_VE).with("Ex12", D::Double(0.5)),
        desc("null").with("PrVN", D::Integer(3)).with("PrVe", D::Integer(PV3_VE)).with("Ex12", D::Double(0.5)),
        raw_desc(3, PV3_VE).with("Ex12", D::Double(0.5)).with("PerV", D::Integer(20)),
        raw_desc(4, PV4_VE).with("Ex12", D::Double(0.5)).with("RHue", D::Integer(10)),
        raw_desc(4, PV4_VE).with("WBal", enm("WBal", "Atmt")).with("Ex12", D::Double(0.5)),
    ];
    for (idx, d) in rejected.into_iter().enumerate() {
        let imp = import(&atn_bytes(vec![raw_item(d)])).unwrap();
        assert_eq!(imp.actions[0].steps[0].command, PHOTOSHOP_STEP, "case {idx}");
        assert_eq!(imp.unsupported.len(), 1, "case {idx}");
    }
}

#[test]
fn process_versions_5_and_6_keep_existing_behaviour() {
    for (prvn, prve) in [(5, PV5_VE), (6, PV6_VE)] {
        let recorded = raw_desc(prvn, prve).with("Ex12", D::Double(0.5)).with("Cr12", D::Integer(10));
        let mut s = mid_grey_session();
        let loaded = s.execute("actions.load", json!({"data": b64(&atn_bytes(vec![raw_item(recorded.clone())]))})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "PV {prvn}: {loaded}");
        assert_eq!(s.actions().list.actions()[0].steps[0].command, "filter.cameraRaw", "PV {prvn}");

        let played = s.execute("actions.play", json!({"action": "Develop"})).unwrap();
        assert!(played.get("failed").is_none(), "PV {prvn}: {played}");
        assert!(center_rgb(&s)[0] > 128, "PV {prvn} exposure +0.5 must brighten mid-grey");

        let saved = s.execute("actions.save", json!({"action": "Develop"})).unwrap();
        let parsed = atn::parse(&photocraft_paint::tile::b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(parsed.actions[0].items[0].descriptor, Some(recorded), "PV {prvn} round-trip");
    }
}
