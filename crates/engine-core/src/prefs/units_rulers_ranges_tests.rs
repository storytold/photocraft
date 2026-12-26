//! Edit › Preferences › Units & Rulers field ranges and clamped loading (#26006).

use serde_json::{Value, json};

use super::{InvalidPref, Preferences, SavedPrefs, SavedPrefsExt, UnitsAndRulers};

fn set(s: &mut crate::Session, path: &str, value: Value) -> crate::Result<Value> {
    s.execute("prefs.set", json!({"path": path, "value": value}))
}

#[test]
fn prefs_set_enforces_units_and_rulers_ranges() {
    let mut s = crate::session();

    let cases: [(&str, &[Value], &[Value]); 4] = [
        ("unitsAndRulers.columnWidth", &[json!(0.1), json!(180.0), json!(600.0)], &[json!(0.0), json!(0.09), json!(-1.0), json!(600.1), json!(9999.0)]),
        ("unitsAndRulers.gutter", &[json!(0.0), json!(12.0), json!(600.0)], &[json!(-0.01), json!(-5.0), json!(600.1), json!(9999.0)]),
        ("unitsAndRulers.printResolution", &[json!(0.025), json!(300.0), json!(10_000.0)], &[json!(0.0), json!(0.024), json!(-10.0), json!(10_000.1)]),
        ("unitsAndRulers.screenResolution", &[json!(0.025), json!(72.5), json!(10_000.0)], &[json!(0.0), json!(0.024), json!(-10.0), json!(10_000.1)]),
    ];

    for (path, accepted, rejected) in cases {
        for value in accepted {
            set(&mut s, path, value.clone()).unwrap_or_else(|e| panic!("{path} = {value}: {e}"));
            assert_eq!(s.execute("prefs.get", json!({"path": path})).unwrap(), *value, "{path}");
        }
        let before = s.prefs().units_and_rulers.clone();
        for value in rejected {
            assert!(set(&mut s, path, value.clone()).is_err(), "{path} should reject {value}");
            assert_eq!(s.prefs().units_and_rulers, before, "{path} rejected {value} must not mutate prefs");
        }
    }

    // Whole-section writes via `prefs.set` and direct `Preferences::set` also reject out-of-range values.
    let before = s.prefs().units_and_rulers.clone();
    for bad_section in [json!({"columnWidth": 0.0}), json!({"gutter": 9999.0}), json!({"printResolution": 0.0}), json!({"screenResolution": 9_999_999.0})] {
        assert!(set(&mut s, "unitsAndRulers", bad_section.clone()).is_err(), "section {bad_section}");
        assert_eq!(s.prefs().units_and_rulers, before);

        let mut direct = Preferences::default();
        assert!(direct.set("unitsAndRulers", bad_section.clone()).is_err(), "direct {bad_section}");
        assert_eq!(direct.units_and_rulers, UnitsAndRulers::default());
    }
}

#[test]
fn settings_files_clamp_out_of_range_units_and_rulers_values() {
    let mut s = crate::session();
    let low = r#"{"unitsAndRulers":{"columnWidth":0,"gutter":-5,"printResolution":0,"screenResolution":0.01}}"#;
    let invalid = s.load_prefs_json(low).unwrap();
    assert!(invalid.is_empty(), "clamped values should not be reported invalid: {invalid:?}");
    let ur = &s.prefs().units_and_rulers;
    assert_eq!(ur.column_width, 0.1);
    assert_eq!(ur.gutter, 0.0);
    assert_eq!(ur.print_resolution, 0.025);
    assert_eq!(ur.screen_resolution, 0.025);

    let high = r#"{"unitsAndRulers":{"columnWidth":9999,"gutter":9999,"printResolution":9999999,"screenResolution":1e300}}"#;
    let invalid = s.load_prefs_json(high).unwrap();
    assert!(invalid.is_empty(), "clamped values should not be reported invalid: {invalid:?}");
    let ur = &s.prefs().units_and_rulers;
    assert_eq!(ur.column_width, 600.0);
    assert_eq!(ur.gutter, 600.0);
    assert_eq!(ur.print_resolution, 10_000.0);
    assert_eq!(ur.screen_resolution, 10_000.0);

    // Non-numeric values still fall back to defaults and report invalid.
    let bad = r#"{"unitsAndRulers":{"columnWidth":"wide","gutter":15,"printResolution":true,"screenResolution":null}}"#;
    let invalid = s.load_prefs_json(bad).unwrap();
    let paths: Vec<_> = invalid.iter().map(InvalidPref::path).collect();
    assert!(paths.contains(&"unitsAndRulers.columnWidth".to_string()), "{paths:?}");
    assert!(paths.contains(&"unitsAndRulers.printResolution".to_string()), "{paths:?}");
    assert!(paths.contains(&"unitsAndRulers.screenResolution".to_string()), "{paths:?}");
    let defaults = UnitsAndRulers::default();
    let ur = &s.prefs().units_and_rulers;
    assert_eq!(ur.column_width, defaults.column_width);
    assert_eq!(ur.gutter, 15.0);
    assert_eq!(ur.print_resolution, defaults.print_resolution);
    assert_eq!(ur.screen_resolution, defaults.screen_resolution);

    // TOML config files clamp out-of-range numbers and reject NaN.
    let toml_clamped: craft::settings::DocumentMut =
        "[unitsAndRulers]\ncolumnWidth = 0.0\ngutter = 9999.0\nprintResolution = 0.0\nscreenResolution = 9999999.0\n".parse().unwrap();
    let (loaded, errors) = craft::settings::document::deserialize_sections::<SavedPrefs>(&toml_clamped);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(loaded.prefs.units_and_rulers.column_width, 0.1);
    assert_eq!(loaded.prefs.units_and_rulers.gutter, 600.0);
    assert_eq!(loaded.prefs.units_and_rulers.print_resolution, 0.025);
    assert_eq!(loaded.prefs.units_and_rulers.screen_resolution, 10_000.0);

    let toml_nan: craft::settings::DocumentMut = "[unitsAndRulers]\ncolumnWidth = nan\n".parse().unwrap();
    let (loaded_nan, nan_errors) = craft::settings::document::deserialize_sections::<SavedPrefs>(&toml_nan);
    assert!(!nan_errors.is_empty(), "NaN must remain invalid");
    assert_eq!(loaded_nan.prefs.units_and_rulers.column_width, defaults.column_width);
}
