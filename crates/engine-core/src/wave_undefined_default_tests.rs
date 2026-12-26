//! Wave defaults to repeating edge pixels, including in saved filter settings.

use photocraft_algo::{FilterParams, UndefinedAreas};
use photocraft_color::BlendMode;
use photocraft_doc::SmartFilter;
use serde_json::{Value, json};

fn wave_undefined(params: &Value) -> UndefinedAreas {
    let FilterParams::Wave { undefined, .. } = crate::filters::params_for("filter.distort.wave", params).unwrap() else { panic!("expected Wave") };
    undefined
}

#[test]
fn wave_dialog_schema_defaults_to_repeat() {
    let _session = crate::session();
    let spec = crate::commands::find("filter.distort.wave").unwrap();
    assert!(spec.params.contains(r#""undefinedAreas":"wrap|repeat"="repeat""#));
}

#[test]
fn wave_defaults_to_repeat_without_changing_explicit_values_or_offset() {
    assert_eq!(wave_undefined(&json!({})), UndefinedAreas::Repeat);
    assert_eq!(wave_undefined(&json!({"undefinedAreas": "repeat"})), UndefinedAreas::Repeat);
    assert_eq!(wave_undefined(&json!({"undefinedAreas": "wrap"})), UndefinedAreas::Wrap);
    assert_eq!(wave_undefined(&json!({"undefinedAreas": "transparent"})), UndefinedAreas::Transparent);
    assert_eq!(wave_undefined(&json!({"undefinedAreas": null})), UndefinedAreas::Wrap);
    let FilterParams::Offset { undefined, .. } = crate::filters::params_for("filter.other.offset", &json!({})).unwrap() else { panic!("expected Offset") };
    assert_eq!(undefined, UndefinedAreas::Wrap);
}

#[test]
fn wave_actions_write_the_rendered_default() {
    let _session = crate::session();
    for (params, expected) in [
        (json!({}), "repeat"),
        (json!({"undefinedAreas": "wrap"}), "wrap"),
        (json!({"undefinedAreas": "repeat"}), "repeat"),
        (json!({"undefinedAreas": null}), "wrap"),
    ] {
        let action = crate::actions_cmds::Action::new("Wave", vec![crate::actions_cmds::ActionStep::new("filter.distort.wave", params.clone())]);
        let (bytes, skipped) = crate::atn_cmds::export("Set", &[&action], &[], false).unwrap();
        assert!(skipped.is_empty());
        let imported = crate::atn_cmds::import(&bytes).unwrap();
        assert_eq!(imported.actions[0].steps[0].params["undefinedAreas"], expected);
    }
}

#[test]
fn wave_smart_filters_write_the_rendered_default() {
    for (params, expected) in [
        (json!({}), "repeat"),
        (json!({"undefinedAreas": "wrap"}), "wrap"),
        (json!({"undefinedAreas": "repeat"}), "repeat"),
        (json!({"undefinedAreas": null}), "wrap"),
    ] {
        let filter = SmartFilter { command: "filter.distort.wave".into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true };
        let item = photocraft_io::smart_map::item_for_filter(&filter).unwrap();
        assert_eq!(photocraft_io::smart_map::filter_from_item(&item).params["undefinedAreas"], expected);
    }
}
