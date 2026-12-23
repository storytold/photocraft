//! #28029: a Levels step with an Auto flag in its composite entry runs Auto or is reported.

use super::stylize_tests::load_items;
use super::*;
use crate::actions_cmds::ActionsExt;

/// A Levels step whose only entry is the composite, holding `flags` and, optionally, a gamma.
fn levels_item(flags: &[&str], gamma: Option<f64>) -> AtnItem {
    let mut entry = Descriptor::new("LvlA").with("Chnl", channel_ref(None));
    for flag in flags {
        entry = entry.with(flag, D::Boolean(true));
    }
    if let Some(g) = gamma {
        entry = entry.with("Gmm ", D::Double(g));
    }
    let descriptor = Descriptor::new("null").with("Adjs", D::List(vec![D::Descriptor(entry)]));
    AtnItem { event: AtnEvent::Code(*b"Lvls"), descriptor: Some(descriptor), ..Default::default() }
}

fn loaded(flags: &[&str], gamma: Option<f64>) -> (String, Value) {
    let s = load_items(vec![levels_item(flags, gamma)]);
    let step = &s.actions().list.actions()[0].steps[0];
    (step.command.clone(), step.params.clone())
}

#[test]
fn a_computable_flag_in_the_composite_entry_loads_as_its_command() {
    for flag in ["AuCo", "autoContrast"] {
        assert_eq!(loaded(&[flag], None), ("image.autoContrast".to_string(), json!({})), "{flag}");
    }
    assert_eq!(loaded(&["Auto"], None), ("image.autoTone".to_string(), json!({})));
}

#[test]
fn a_flag_that_cannot_be_computed_is_reported() {
    let cases: [&[&str]; 5] = [
        &["Auto", "autoNeutrals"],
        &["AuCo", "autoNeutrals"],
        &["autoBlackWhite"],
        &["autoBlackWhite", "autoNeutrals"],
        &["autoMachineLearning", "autoFaces"],
    ];
    for flags in cases {
        assert_eq!(loaded(flags, None).0, PHOTOSHOP_STEP, "{flags:?}");
    }
}

#[test]
fn a_flag_beside_values_keeps_the_values() {
    assert_eq!(loaded(&["AuCo"], Some(1.5)), ("image.adjustments.levels".to_string(), json!({"gamma": 1.5})));
}
