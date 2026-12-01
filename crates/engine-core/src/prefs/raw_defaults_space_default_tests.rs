use craft_cms::{Builtin, Profile};
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::json;

use super::SavedPrefsExt;

const SPACE: &str = "rawDefaults.colorSpace";

#[test]
fn raw_defaults_uses_display_p3_on_fresh_settings_and_after_reset() {
    let mut s = crate::session();
    let get = json!({"path": SPACE});
    assert_eq!(s.execute("prefs.get", get.clone()).unwrap(), "displayP3");

    for reset in ["rawDefaults", SPACE] {
        s.execute("prefs.set", json!({"path": SPACE, "value": "adobeRgb"})).unwrap();
        assert_eq!(s.execute("prefs.get", get.clone()).unwrap(), "adobeRgb");
        s.execute("prefs.reset", json!({"path": reset})).unwrap();
        assert_eq!(s.execute("prefs.get", get.clone()).unwrap(), "displayP3");
    }
}

#[test]
fn saved_raw_color_spaces_load_unchanged() {
    for choice in super::RawColorSpace::NAMES {
        let mut s = crate::session();
        let saved = json!({"rawDefaults": {"colorSpace": choice}}).to_string();
        assert!(s.load_prefs_json(&saved).unwrap().is_empty(), "{choice}");
        assert_eq!(s.execute("prefs.get", json!({"path": SPACE})).unwrap(), *choice);
    }
}

#[test]
fn batch_raw_opens_with_the_factory_display_p3_profile() {
    let (width, height) = (24, 16);
    let raw = DngSpec::cfa(width, height, mosaic(&scene(width, height), width, [0, 1, 1, 2], 0, 65535)).build();
    let mut s = crate::session();
    // Batch passes the RAW workflow defaults to the scratch session before opening each input.
    s.batch_raw_open = Some(s.prefs().raw_defaults.clone());
    crate::file_cmds::open_bytes_as(&mut s, "IMG_0001.dng", &raw, None, None).unwrap();

    let doc = &s.active().unwrap().doc;
    let profile = Profile::parse(doc.icc_profile.as_ref().unwrap()).unwrap();
    assert!(profile.same_colors(Builtin::DisplayP3.profile()));
    assert_eq!(doc.resolution_dpi, 300.0);
    assert_eq!(doc.depth, photocraft_color::SampleType::U16);
}
