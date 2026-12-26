use crate::actions_cmds::ActionsExt;
use serde_json::json;

#[test]
fn apply_style_keeps_the_preset_in_the_action_and_out_of_history() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let first = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
    s.execute("actions.record", json!({"name": "Decorate"})).unwrap();
    let result = s.execute("style.presets.apply", json!({"preset": "Gold"})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();

    assert_eq!(result["layers"].as_array().unwrap().len(), 2);
    let step = &s.actions().list.actions()[0].steps[0];
    assert_eq!(step.command, "style.presets.apply");
    assert_eq!(step.params["preset"], "Gold");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Apply Style"));
}
