//! #14247: Gray working built-ins and numeric Spot settings retain stable IDs and preferences.
//! Non-default Spot command runs belong in the serial global_state suite: they change a process-wide compositor setting.

use super::*;

#[test]
fn gray_working_list_has_the_presets_in_order_and_resolves_as_gray() {
    let expected = [
        "dot-gain-10-approx",
        "dot-gain-15-approx",
        "dot-gain-20-compat",
        "dot-gain-25-approx",
        "dot-gain-30-approx",
        "gray-gamma-1.8",
        "gray-gamma-2.2",
        "sgray",
    ];
    assert_eq!(Builtin::GRAY_WORKING_SPACES.map(Builtin::id), expected);
    let mut session = crate::session();
    for id in expected {
        let settings = ColorSettings { working_gray: id.into(), ..ColorSettings::default() };
        assert!(validate_settings(&settings).is_ok(), "{id}");
        session.color_mut().settings = settings;
        let profile = session.color().working(ColorMode::Grayscale);
        assert_eq!(profile.color_space, ColorSpace::Gray);
        assert_eq!(profile.description, Builtin::from_id(id).unwrap().description());
        let bytes = profile.to_bytes();
        assert!(Profile::parse(&bytes).is_ok(), "the working profile can be embedded");
    }
}

#[test]
fn existing_gray_ids_defaults_and_saved_numeric_spot_values_stay_compatible() {
    assert_eq!(ColorSettings::default().working_gray, "dot-gain-20-compat");
    assert_eq!(Builtin::DotGain20Compat.profile().gray_trc, Some(craft_cms::Curve::Gamma(1.732)));
    for id in ["dot-gain-20-compat", "sgray", "gray-gamma-2.2"] {
        for spot in [0.0, 10.0, 12.5, 15.0, 20.0, 25.0, 30.0, 49.0] {
            let before = ColorSettings { working_gray: id.into(), spot_dot_gain: spot, ..ColorSettings::default() };
            assert!(validate_settings(&before).is_ok());
            let saved = serde_json::to_value(&before).unwrap();
            assert!(saved["spotDotGain"].is_number(), "automation and saved prefs remain numeric");
            let loaded: ColorSettings = serde_json::from_value(saved).unwrap();
            assert_eq!(loaded.working_gray, id);
            assert_eq!(loaded.spot_dot_gain, spot);
        }
    }
    // This core-only trial does not install the application registry; inspect its owning command table.
    let spec = specs().into_iter().find(|spec| spec.id == "edit.colorSettings").unwrap();
    assert!(spec.params.contains("\"spotDotGain\":0..49=20"));
    for b in Builtin::GRAY_WORKING_SPACES {
        assert!(spec.params.contains(b.id()));
    }
}
