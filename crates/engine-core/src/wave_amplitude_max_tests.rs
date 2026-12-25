//! Wave's maximum amplitude starts at 2 for commands, while existing smart filters keep their values.

use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
use serde_json::json;

#[test]
fn wave_amplitude_max_has_a_two_point_command_minimum() {
    let _session = crate::session();
    let command = "filter.distort.wave";
    assert!(crate::filters::validate_params(command, &json!({"amplitudeMax": 1})).is_err());
    assert!(crate::filters::validate_params(command, &json!({"amplitudeMax": 2})).is_ok());
    assert!(crate::filters::validate_params(command, &json!({"amplitudeMin": 1})).is_ok());
    let photocraft_algo::FilterParams::Wave { amplitude_max, .. } = crate::filters::params_for(command, &json!({"amplitudeMax": 1})).unwrap() else {
        panic!("expected Wave parameters");
    };
    assert_eq!(amplitude_max, 1.0, "stored filters retain their rendering");
}

#[test]
fn a_wave_action_with_amplitude_max_one_stays_a_photoshop_step() {
    let file = AtnFile {
        name: UnicodeString::new_nul("Wave"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("A"),
            items: vec![AtnItem {
                event: AtnEvent::Code(*b"Wave"),
                dictionary: b"Wave".to_vec(),
                descriptor: Some(Descriptor::new("null").with("AmMx", D::Integer(1))),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let imported = crate::atn_cmds::import(&atn::write(&file).unwrap()).unwrap();
    assert_eq!(imported.actions[0].steps[0].command, crate::atn_cmds::PHOTOSHOP_STEP);
}
