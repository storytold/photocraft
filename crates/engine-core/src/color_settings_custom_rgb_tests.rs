//! Edit › Color Settings › Custom RGB working space (#28191):
//! building a generated RGB display profile from a name, gamma, white point and primaries,
//! validating inputs, converting from sRGB, tagging new documents, and persisting across restarts.

use super::*;
use crate::prefs::SavedPrefsExt;
use photocraft_geom::Rect;

const CMD: &str = "edit.colorSettings";

fn example_json() -> Value {
    json!({
        "name": "Example Wide 1.8",
        "gamma": 1.80,
        "white": [0.3127, 0.3290],
        "red": [0.6400, 0.3300],
        "green": [0.2100, 0.7100],
        "blue": [0.1500, 0.0600],
    })
}

fn u8_rgb(pixel: &[f32]) -> [u8; 3] {
    [(pixel[0].clamp(0.0, 1.0) * 255.0).round() as u8, (pixel[1].clamp(0.0, 1.0) * 255.0).round() as u8, (pixel[2].clamp(0.0, 1.0) * 255.0).round() as u8]
}

#[test]
fn example_custom_rgb_matches_measured_colorants_and_srgb_conversions() {
    let mut s = crate::session();
    let reply = s.execute(CMD, json!({"workingRgb": example_json()})).unwrap();
    assert_eq!(reply["working"]["rgb"], "Example Wide 1.8");
    assert_eq!(reply["preset"], CUSTOM_SETTINGS);
    assert_eq!(reply["customRgb"]["name"], "Example Wide 1.8");
    assert_eq!(reply["customRgb"]["gamma"], 1.8);
    assert_eq!(reply["customRgb"]["white"], json!([0.3127, 0.329]));
    assert_eq!(reply["customRgb"]["red"], json!([0.64, 0.33]));
    assert_eq!(reply["customRgb"]["green"], json!([0.21, 0.71]));
    assert_eq!(reply["customRgb"]["blue"], json!([0.15, 0.06]));

    // Verify D50-adapted colorants stored in the generated ICC profile.
    let working = s.color().working(ColorMode::Rgb);
    let parsed = Profile::parse(&working.to_bytes()).unwrap();
    assert_eq!(parsed.description, "Example Wide 1.8");
    assert_eq!(parsed.class, craft_cms::ProfileClass::Display);
    assert_eq!(parsed.color_space, ColorSpace::Rgb);
    let m = parsed.matrix.unwrap();
    // Columns of `matrix` are rXYZ, gXYZ, bXYZ.
    let got_r = [m[0][0], m[1][0], m[2][0]];
    let got_g = [m[0][1], m[1][1], m[2][1]];
    let got_b = [m[0][2], m[1][2], m[2][2]];
    let want_r = [0.6097, 0.3111, 0.0195];
    let want_g = [0.2053, 0.6257, 0.0609];
    let want_b = [0.1492, 0.0632, 0.7446];
    for (label, got, want) in [("red", got_r, want_r), ("green", got_g, want_g), ("blue", got_b, want_b)] {
        for c in 0..3 {
            assert!((got[c] - want[c]).abs() < 5e-4, "{label}[{c}]: got {:.4}, want {:.4}", got[c], want[c]);
        }
    }

    // Convert an sRGB document to the custom working RGB (relative colorimetric, BPC on, dither off).
    let swatches: [([u8; 3], [u8; 3]); 7] = [
        ([200, 30, 30], [157, 23, 23]),
        ([30, 60, 200], [31, 46, 184]),
        ([255, 255, 255], [255, 255, 255]),
        ([192, 192, 192], [179, 179, 179]),
        ([128, 128, 128], [109, 109, 109]),
        ([64, 64, 64], [49, 49, 49]),
        ([0, 0, 0], [0, 0, 0]),
    ];
    s.execute("file.new", json!({"width": 16, "height": 4, "mode": "rgb", "depth": 8, "profile": "srgb"})).unwrap();
    s.edit("paint swatches", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        for (i, (src, _)) in swatches.iter().enumerate() {
            let color = [f32::from(src[0]) / 255.0, f32::from(src[1]) / 255.0, f32::from(src[2]) / 255.0, 1.0];
            surf.fill_rect(Rect::new(i as i32, 0, (i + 1) as i32, 4), &color);
        }
        Ok(())
    })
    .unwrap();
    s.execute("edit.convertToProfile", json!({"profile": "working-rgb", "intent": "relative", "bpc": true, "dither": false})).unwrap();

    let doc = &s.active().unwrap().doc;
    assert_eq!(Profile::parse(doc.icc_profile.as_ref().unwrap()).unwrap().description, "Example Wide 1.8");
    let surf = doc.layers[0].surface().unwrap();
    for (i, (src, want)) in swatches.iter().enumerate() {
        let got = u8_rgb(&surf.pixel(i as i32, 1));
        for c in 0..3 {
            let diff = i16::from(got[c]) - i16::from(want[c]);
            assert!(diff.abs() <= 1, "swatch {src:?} channel {c}: got {got:?}, want {want:?}");
        }
        if src[0] == src[1] && src[1] == src[2] {
            assert_eq!(got[0], got[1], "gray {src:?} must stay neutral: {got:?}");
            assert_eq!(got[1], got[2], "gray {src:?} must stay neutral: {got:?}");
        }
        if *src == [0, 0, 0] || *src == [255, 255, 255] {
            assert_eq!(got, *src, "black and white must stay exact");
        }
    }
}

#[test]
fn custom_rgb_accepts_object_point_syntax_and_rounds_to_measured_decimals() {
    let mut s = crate::session();
    let reply = s
        .execute(
            CMD,
            json!({
                "workingRgb": {
                    "name": "Object Points",
                    "gamma": 1.804,
                    "white": {"x": 0.31274, "y": 0.32904},
                    "red": {"x": 0.64004, "y": 0.33004},
                    "green": {"x": 0.21004, "y": 0.71004},
                    "blue": {"x": 0.15004, "y": 0.06004},
                }
            }),
        )
        .unwrap();
    assert_eq!(reply["customRgb"]["gamma"], 1.8);
    assert_eq!(reply["customRgb"]["white"], json!([0.3127, 0.329]));
    assert_eq!(reply["working"]["rgb"], "Object Points");
}

#[test]
fn invalid_custom_rgb_sets_are_refused_with_named_errors_and_leave_working_rgb_unchanged() {
    let mut s = crate::session();
    s.execute(CMD, json!({"workingRgb": "display-p3"})).unwrap();
    let before = s.color().settings.clone();

    let bad_cases: [(&str, Value, &str); 14] = [
        (
            "gamma below 0.75",
            json!({"name": "Bad", "gamma": 0.74, "white": [0.3127, 0.329], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "gamma",
        ),
        (
            "gamma above 3.00",
            json!({"name": "Bad", "gamma": 3.01, "white": [0.3127, 0.329], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "gamma",
        ),
        ("x below 0", json!({"name": "Bad", "gamma": 1.8, "white": [-0.01, 0.329], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}), "white"),
        ("y above 1", json!({"name": "Bad", "gamma": 1.8, "white": [0.3127, 0.329], "red": [0.64, 1.01], "green": [0.21, 0.71], "blue": [0.15, 0.06]}), "red"),
        (
            "x + y > 1 on red",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.3127, 0.329], "red": [0.65, 0.40], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "red",
        ),
        (
            "x + y > 1 on white",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.60, 0.50], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "white",
        ),
        (
            "equal primaries red=green",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.3127, 0.329], "red": [0.64, 0.33], "green": [0.64, 0.33], "blue": [0.15, 0.06]}),
            "equal",
        ),
        (
            "equal primaries green=blue",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.3127, 0.329], "red": [0.64, 0.33], "green": [0.15, 0.06], "blue": [0.15, 0.06]}),
            "equal",
        ),
        (
            "collinear primaries",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.35, 0.35], "red": [0.20, 0.20], "green": [0.35, 0.35], "blue": [0.50, 0.50]}),
            "collinear",
        ),
        (
            "white outside primary triangle",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.10, 0.10], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "white",
        ),
        (
            "white on triangle edge",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.425, 0.52], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "white",
        ),
        (
            "white y == 0",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.3127, 0.0], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "white",
        ),
        (
            "blue y == 0",
            json!({"name": "Bad", "gamma": 1.8, "white": [0.3127, 0.329], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.0]}),
            "blue",
        ),
        (
            "empty name",
            json!({"name": "   ", "gamma": 1.8, "white": [0.3127, 0.329], "red": [0.64, 0.33], "green": [0.21, 0.71], "blue": [0.15, 0.06]}),
            "name",
        ),
    ];

    for (label, value, expected_substr) in bad_cases {
        let err = s.execute(CMD, json!({"workingRgb": value})).expect_err(label).to_string();
        assert!(err.contains(expected_substr), "{label}: expected `{expected_substr}` in error `{err}`");
        assert_eq!(s.color().settings, before, "{label}: working RGB must stay unchanged");
    }

    // Non-finite values (through CustomRgb::validated and spec string parsing).
    for bad_gamma in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let bad = CustomRgb { name: "NonFinite".into(), gamma: bad_gamma, white: [0.3127, 0.329], red: [0.64, 0.33], green: [0.21, 0.71], blue: [0.15, 0.06] };
        let err = bad.build_profile().unwrap_err();
        assert!(err.contains("gamma"), "{bad_gamma}: {err}");
    }
    for bad_coord in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let bad = CustomRgb { name: "NonFinite".into(), gamma: 1.8, white: [0.3127, 0.329], red: [bad_coord, 0.33], green: [0.21, 0.71], blue: [0.15, 0.06] };
        let err = bad.build_profile().unwrap_err();
        assert!(err.contains("red"), "{bad_coord}: {err}");
    }
    let bad_spec = "custom-rgb;name=Inf;gamma=inf;white=0.3127,0.3290;red=0.6400,0.3300;green=0.2100,0.7100;blue=0.1500,0.0600";
    let err = s.execute(CMD, json!({"workingRgb": bad_spec})).unwrap_err().to_string();
    assert!(err.contains("gamma"), "{err}");
    assert_eq!(s.color().settings, before);
}

#[test]
fn new_document_is_tagged_with_custom_rgb_by_name() {
    let mut s = crate::session();
    s.execute(CMD, json!({"workingRgb": example_json()})).unwrap();

    // Default new RGB document uses the custom working RGB by name.
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb"})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(s.color().document_profile(doc).description, "Example Wide 1.8");
    let info = s.execute("edit.profileInfo", json!({})).unwrap();
    assert_eq!(info["profile"]["description"], "Example Wide 1.8");

    // Explicitly tagging with working-rgb embeds the generated ICC profile bytes with that name.
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "profile": "working-rgb"})).unwrap();
    let tagged = &s.active().unwrap().doc;
    let embedded = Profile::parse(tagged.icc_profile.as_ref().expect("embedded ICC bytes")).unwrap();
    assert_eq!(embedded.description, "Example Wide 1.8");
    assert_eq!(embedded.copyright, craft_cms::builtin::COPYRIGHT);
}

#[test]
fn custom_rgb_survives_restart_and_existing_builtin_and_file_settings_keep_working() {
    let mut s = crate::session();
    // Include path-like characters and Unicode in the name to ensure canonical encoding never
    // triggers filesystem path detection or loses characters.
    let tricky_name = "Studio D65/1.8: custom.icc — é";
    let mut spec_obj = example_json();
    spec_obj["name"] = json!(tricky_name);
    s.execute(CMD, json!({"workingRgb": spec_obj})).unwrap();
    assert!(!s.color().working_reads_file(None, ColorMode::Rgb), "custom RGB is generated in memory, not read from disk");

    // Persist to a real settings store (config.toml) and reopen in a fresh session (simulating restart).
    let dir = tempfile::tempdir().unwrap();
    let mut store = craft::settings::SettingsStore::open_with(crate::prefs::store_options(Some(dir.path()))).0;
    let saved = s.saved_prefs();
    store.update(|p| *p = saved);
    store.flush().unwrap();
    drop(store);

    let (reloaded, _) = craft::settings::SettingsStore::read(&crate::prefs::store_options(Some(dir.path())));
    let mut s2 = crate::session();
    s2.set_saved_prefs(reloaded);

    let readback = s2.execute(CMD, json!({})).unwrap();
    assert_eq!(readback["working"]["rgb"], tricky_name);
    assert_eq!(readback["customRgb"]["name"], tricky_name);
    assert_eq!(readback["customRgb"]["gamma"], 1.8);
    assert_eq!(readback["customRgb"]["white"], json!([0.3127, 0.329]));
    assert_eq!(readback["customRgb"]["red"], json!([0.64, 0.33]));
    assert_eq!(readback["customRgb"]["green"], json!([0.21, 0.71]));
    assert_eq!(readback["customRgb"]["blue"], json!([0.15, 0.06]));
    assert_eq!(s2.color().working(ColorMode::Rgb).description, tricky_name);

    // Built-in working RGB still works after custom RGB.
    let builtin_reply = s2.execute(CMD, json!({"workingRgb": "adobe-rgb-compat"})).unwrap();
    assert!(builtin_reply["customRgb"].is_null());
    assert_eq!(builtin_reply["settings"]["workingRgb"], "adobe-rgb-compat");
    assert_eq!(s2.color().working(ColorMode::Rgb).description, Builtin::AdobeRgbCompat.description());

    // An `.icc` file path working RGB still works and converts as before.
    let icc_path = dir.path().join("p3.icc");
    std::fs::write(&icc_path, Builtin::DisplayP3.profile().to_bytes().as_slice()).unwrap();
    let file_reply = s2.execute(CMD, json!({"workingRgb": icc_path.to_string_lossy()})).unwrap();
    assert!(file_reply["customRgb"].is_null());
    assert_eq!(s2.color().working(ColorMode::Rgb).description, Builtin::DisplayP3.description());
    assert!(s2.color().working_reads_file(None, ColorMode::Rgb));
}

#[test]
fn generated_profile_uses_our_own_copyright_text() {
    let custom = CustomRgb::from_json(&example_json()).unwrap();
    let profile = custom.build_profile().unwrap();
    let parsed = Profile::parse(&profile.to_bytes()).unwrap();
    assert_eq!(parsed.copyright, craft_cms::builtin::COPYRIGHT);
    assert!(!parsed.copyright.is_empty());
    assert!(parsed.copyright.contains("CC0-1.0"));
}

#[test]
fn custom_rgb_spec_string_is_stored_in_canonical_form() {
    let mut s = crate::session();
    let obj_reply = s
        .execute(
            CMD,
            json!({
                "workingRgb": {
                    "name": "A/B:C",
                    "gamma": 1.80,
                    "white": [0.3127, 0.3290],
                    "red": [0.6400, 0.3300],
                    "green": [0.2100, 0.7100],
                    "blue": [0.1500, 0.0600],
                }
            }),
        )
        .unwrap();
    let canonical = obj_reply["settings"]["workingRgb"].as_str().unwrap().to_string();
    assert!(!canonical.contains('/'));
    assert!(!canonical.contains(':'));

    // Reset, then pass a non-canonical spec string (reordered fields, raw `/` and `:`, extra decimals).
    let mut s2 = crate::session();
    let raw_spec = "custom-rgb;gamma=1.804;blue=0.15004,0.06004;name=A%2fB:C;white=0.31274,0.32904;red=0.64004,0.33004;green=0.21004,0.71004";
    let str_reply = s2.execute(CMD, json!({"workingRgb": raw_spec})).unwrap();
    assert_eq!(str_reply["settings"]["workingRgb"].as_str(), Some(canonical.as_str()));
    assert_eq!(str_reply["working"]["rgb"], "A/B:C");
    assert_eq!(str_reply["customRgb"]["gamma"], 1.8);

    // Invalid percent escape is rejected.
    let bad_escape = "custom-rgb;name=Bad%2G;gamma=1.80;white=0.3127,0.3290;red=0.6400,0.3300;green=0.2100,0.7100;blue=0.1500,0.0600";
    assert!(s2.execute(CMD, json!({"workingRgb": bad_escape})).is_err());

    // Passing a non-canonical custom monitorProfile with "Monitor Color" canonicalizes both
    // monitorProfile and workingRgb so a subsequent query preserves the preset.
    let mut s3 = crate::session();
    let mc = s3.execute(CMD, json!({"preset": "Monitor Color", "monitorProfile": raw_spec})).unwrap();
    assert_eq!(mc["preset"], "Monitor Color");
    assert_eq!(mc["settings"]["monitorProfile"].as_str(), Some(canonical.as_str()));
    assert_eq!(mc["settings"]["workingRgb"].as_str(), Some(canonical.as_str()));
    let query = s3.execute(CMD, json!({})).unwrap();
    assert_eq!(query["preset"], "Monitor Color");
}

#[test]
fn working_rgb_null_is_ignored_while_invalid_types_are_refused() {
    let mut s = crate::session();
    s.execute(CMD, json!({"workingRgb": "display-p3"})).unwrap();
    let before = s.color().settings.clone();

    let reply = s.execute(CMD, json!({"workingRgb": Value::Null})).unwrap();
    assert_eq!(reply["settings"]["workingRgb"], "display-p3");
    assert_eq!(s.color().settings, before);

    for bad in [json!(42), json!(true), json!([])] {
        assert!(s.execute(CMD, json!({"workingRgb": bad})).is_err(), "{bad} must be refused");
        assert_eq!(s.color().settings, before);
    }
}

#[test]
fn custom_rgb_working_profile_is_cached_and_refreshed_on_change() {
    let mut s = crate::session();
    s.execute(CMD, json!({"workingRgb": example_json()})).unwrap();
    let first = s.color().working(ColorMode::Rgb);
    let second = s.color().working(ColorMode::Rgb);
    assert!(Arc::ptr_eq(&first, &second), "repeated working() calls should return the cached Arc<Profile>");

    let mut updated = example_json();
    updated["gamma"] = json!(2.20);
    s.execute(CMD, json!({"workingRgb": updated})).unwrap();
    let third = s.color().working(ColorMode::Rgb);
    assert!(!Arc::ptr_eq(&first, &third), "changing custom RGB spec must refresh the cached profile");
    assert_eq!(third.description, "Example Wide 1.8");
}

#[test]
fn thin_nearly_collinear_primary_triangle_is_refused() {
    let mut s = crate::session();
    // Non-zero area (|area2| = 6e-5 < 1e-4) with white strictly inside the sliver.
    let err = s
        .execute(
            CMD,
            json!({
                "workingRgb": {
                    "name": "Sliver",
                    "gamma": 1.8,
                    "white": [0.3500, 0.3501],
                    "red": [0.2000, 0.2000],
                    "green": [0.3500, 0.3502],
                    "blue": [0.5000, 0.5000],
                }
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("primaries") && err.contains("red") && err.contains("green") && err.contains("blue"), "unexpected error: {err}");
}
