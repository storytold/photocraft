//! #26687: Trim greys Transparent pixels while a Background layer is visible and opens on Top left pixel color, also
//! when Transparent pixels was the remembered choice; the four sides keep their stored values. With the Background
//! hidden, or none, Transparent pixels takes a pick again.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use crate::new_doc_remember_tests::{AppHarness, app, harness};

const COMMAND: &str = "image.trim";

fn based_on_row(h: &mut AppHarness) -> craft::ui::patterns::form_dialogs::Param {
    let spec = photocraft_engine::commands::find(COMMAND).unwrap().params;
    super::params(h.state_mut(), COMMAND, spec).into_iter().find(|p| p.key == "basedOn").expect("a Based On row")
}

fn field(h: &AppHarness, id: craft::ui::dialog::DialogId, key: &str) -> Option<Value> {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the Trim dialog");
    serde_json::to_value(dialog.fields()).ok()?.get(key).cloned()
}

fn set(h: &mut AppHarness, id: craft::ui::dialog::DialogId, key: &str, value: Value) -> bool {
    let ctx = h.ctx.clone();
    let ok = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).is_ok();
    h.run_steps(2);
    ok
}

fn background_id(h: &AppHarness) -> u64 {
    h.state().session.active().unwrap().doc.background().expect("a Background").id.0
}

#[test]
fn a_visible_background_greys_transparent_pixels_and_opens_on_top_left() {
    let mut a = app();
    a.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let mut h = harness(a);
    let row = based_on_row(&mut h);
    assert!(!row.option_enabled("transparent"), "Transparent pixels greyed");
    assert!(row.option_enabled("topLeft") && row.option_enabled("bottomRight"));
    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert_eq!(field(&h, id, "basedOn"), Some(json!("topLeft")));
    assert!(!set(&mut h, id, "basedOn", json!("transparent")), "the greyed choice can't be picked");
    assert_eq!(field(&h, id, "basedOn"), Some(json!("topLeft")));
}

#[test]
fn a_remembered_transparent_choice_opens_on_top_left_and_keeps_the_sides() {
    let mut a = app();
    a.run("file.new", json!({"width": 48, "height": 32, "background": "transparent"})).unwrap();
    a.run("select.rect", json!({"x": 5, "y": 5, "width": 30, "height": 20})).unwrap();
    a.run("edit.fill", json!({"color": "#000000"})).unwrap();
    a.run("select.deselect", json!({})).unwrap();
    let mut h = harness(a);
    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert!(set(&mut h, id, "basedOn", json!("transparent")));
    assert!(set(&mut h, id, "top", json!(false)));
    assert!(set(&mut h, id, "right", json!(false)));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);

    h.state_mut().run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert_eq!(field(&h, id, "basedOn"), Some(json!("topLeft")));
    assert_eq!(field(&h, id, "top"), Some(json!(false)), "the sides keep their stored values");
    assert_eq!(field(&h, id, "left"), Some(json!(true)));
    assert_eq!(field(&h, id, "bottom"), Some(json!(true)));
    assert_eq!(field(&h, id, "right"), Some(json!(false)));
}

#[test]
fn a_hidden_background_leaves_transparent_pixels_available() {
    let mut a = app();
    a.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let mut h = harness(a);
    let background = background_id(&h);
    h.state_mut().run("layer.setProps", json!({"layer": background, "visible": false})).unwrap();
    assert!(based_on_row(&mut h).option_enabled("transparent"));
    let id = super::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(4);
    assert!(set(&mut h, id, "basedOn", json!("transparent")));
}
