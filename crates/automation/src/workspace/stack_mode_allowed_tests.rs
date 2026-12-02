//! Stack Mode commands are in-memory on an embedded smart object (#18298).

use super::authorize_engine_command;

const STACK_MODES: &[&str] = &[
    "layer.smartObjects.stackMode.none",
    "layer.smartObjects.stackMode.entropy",
    "layer.smartObjects.stackMode.kurtosis",
    "layer.smartObjects.stackMode.maximum",
    "layer.smartObjects.stackMode.mean",
    "layer.smartObjects.stackMode.median",
    "layer.smartObjects.stackMode.minimum",
    "layer.smartObjects.stackMode.range",
    "layer.smartObjects.stackMode.skewness",
    "layer.smartObjects.stackMode.standardDeviation",
    "layer.smartObjects.stackMode.summation",
    "layer.smartObjects.stackMode.variance",
];

#[test]
fn stack_mode_commands_are_allowed_without_a_path() {
    for id in STACK_MODES {
        assert!(
            authorize_engine_command(id, &serde_json::json!({})).is_ok(),
            "{id} should run over automation"
        );
    }
}

#[test]
fn path_taking_smart_object_commands_stay_refused() {
    for id in [
        "layer.smartObjects.exportContents",
        "layer.smartObjects.replaceContents",
        "layer.smartObjects.relinkToFile",
        "layer.smartObjects.convertToLinked",
    ] {
        assert!(
            authorize_engine_command(id, &serde_json::json!({})).is_err(),
            "{id} still needs a scoped path"
        );
    }
}
