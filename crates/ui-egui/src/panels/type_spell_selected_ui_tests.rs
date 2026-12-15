//! #14184: the Check Spelling dialog opened with Check All Layers off checks every type layer that
//! was selected when it opened, starting at the active one, and keeps that scope when the
//! selection changes while it is open.

use craft::text::ui::spelling::CheckSpellingDialog;
use serde_json::json;

use super::super::spell_enabled_ui_tests::app;
use super::*;

/// The layers of the dialog's words, in its order.
fn layers(app: &PhotocraftApp) -> Vec<u64> {
    app.framework.dialogs.get::<CheckSpellingDialog>().expect("the Check Spelling dialog is open").items().iter().map(|i| i.object).collect()
}

#[test]
fn check_all_layers_off_checks_the_selected_type_layers_it_opened_with() {
    let mut app = app(true);
    let bottom = app.run("type.create", json!({"x": 10, "y": 60, "text": "Teh one"})).unwrap()["layer"].as_u64().unwrap();
    let middle = app.run("type.create", json!({"x": 10, "y": 120, "text": "quik two"})).unwrap()["layer"].as_u64().unwrap();
    let top = app.run("type.create", json!({"x": 10, "y": 180, "text": "brwn dog"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": bottom})).unwrap();
    app.run("layer.select", json!({"layer": top, "mode": "add"})).unwrap();
    open_spelling(&mut app, false).unwrap();
    assert_eq!(layers(&app), [top, bottom], "the active top layer, then (wrapping) the selected bottom one; not the middle");

    // Selecting another layer while the dialog is open does not change what it checks.
    app.run("layer.select", json!({"layer": middle})).unwrap();
    let relisted: Vec<u64> = relist(&mut app).iter().map(|i| i.object).collect();
    assert_eq!(relisted, [top, bottom]);
}
