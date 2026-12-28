//! Nested script reads honor the live mask without changing script mutation targets.
use super::mask_replace_selection_tests::{click, new_app};
use crate::{PhotocraftApp, state::Tool};
use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::{Value, json};
use std::sync::Arc;

fn fixture(tool: Tool) -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = new_app();
    let retained = LayerId(app.run("layer.new.layer", json!({"name":"Pix"})).unwrap()["layer"].as_u64().unwrap());
    // Build another real document before beginning the live mask, not by resetting its guard.
    let mut other = (*app.session.active().unwrap().doc).clone();
    other.id = photocraft_doc::DocId::fresh();
    app.session.add_document(other, None);
    app.run("type.create", json!({"text":"OTHER"})).unwrap();
    app.session.set_active(0);
    app.ui.tool = tool;
    click(&mut app, 100.0, 200.0, Modifiers::NONE);
    super::host::type_text(&mut app, "MASK");
    super::end_if_left(&mut app);
    let worker = LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    (app, retained, worker)
}

fn script(app: &mut PhotocraftApp, steps: Value) -> Value {
    app.run("file.scripts.browse", json!({"steps":steps})).unwrap()
}

#[test]
fn actual_text_and_nested_scripts_query_the_live_mask_without_a_selection_or_history_change() {
    for tool in [Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        let (mut app, retained, worker) = fixture(tool);
        let before = app.session.active().unwrap().doc.clone();
        let history = app.session.active().unwrap().history.past_len();
        let text = app.run("file.scripts.browse", json!({"script":"type.info {}"})).unwrap();
        assert_eq!(text["ok"], true);
        assert_eq!(text["results"][0]["result"]["layer"], worker.0);
        assert_eq!(text["results"][0]["result"]["text"], "MASK");
        let nested = script(&mut app, json!([["file.scripts.browse", {"steps":[["type.info", {}]]}]]));
        assert_eq!(nested["ok"], true);
        assert_eq!(nested["results"][0]["result"]["results"][0]["result"]["text"], "MASK");
        assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
        assert_eq!(app.session.active().unwrap().active_layer, Some(retained));
        assert!(app.session.execute("type.info", json!({})).is_err(), "outer script scope must not leak into raw engine calls");
    }
}

#[test]
fn nested_script_explicit_invalid_and_null_selectors_keep_their_command_contract() {
    let (mut app, retained, worker) = fixture(Tool::HorizontalTypeMask);
    for selector in [json!(retained.0), json!("Pix"), json!({"name":"Pix"})] {
        let result = script(&mut app, json!([["type.info", {"layer":selector}]]));
        assert_eq!(result["ok"], false);
        assert!(result["results"][0]["error"].as_str().unwrap().contains("not a type layer"));
    }
    let invalid = script(&mut app, json!([["type.info", {"layer":true}]]));
    assert_eq!(invalid["ok"], false);
    assert!(invalid["results"][0]["error"].as_str().unwrap().contains("`layer`"));
    let null = script(&mut app, json!([["type.info", {"layer":null}]]));
    assert_eq!(null["results"][0]["result"]["layer"], worker.0);
}

#[test]
fn script_document_switch_queries_the_new_documents_type_instead_of_the_mask() {
    let (mut app, _, _) = fixture(Tool::VerticalTypeMask);
    let result = script(&mut app, json!([["document.activate", {"document":1}], ["type.info", {}]]));
    assert_eq!(result["ok"], true);
    assert_eq!(result["results"][1]["result"]["text"], "OTHER");
    assert_eq!(app.session.active_index(), Some(1));
}

#[test]
fn a_script_switch_away_and_back_cannot_revive_the_original_live_query_context() {
    let (mut app, retained, _) = fixture(Tool::HorizontalTypeMask);
    let result = script(&mut app, json!([["document.activate", {"document":1}], ["document.activate", {"document":0}], ["type.info", {}]]));
    assert_eq!(result["ok"], false);
    assert!(result["results"][2]["error"].as_str().unwrap().contains("not a type layer"));
    assert_eq!(app.session.active().unwrap().active_layer, Some(retained));
}

#[test]
fn a_failed_nested_script_does_not_leave_a_query_scope_or_change_mutation_targeting() {
    let (mut app, retained, _) = fixture(Tool::VerticalTypeMask);
    let before = app.session.active().unwrap().doc.clone();
    let result = script(&mut app, json!([["type.setStyle", {"size":24}]]));
    assert_eq!(result["ok"], false);
    assert!(Arc::ptr_eq(&before, &app.session.active().unwrap().doc));
    assert_eq!(app.session.active().unwrap().active_layer, Some(retained));
    assert!(app.session.execute("type.info", json!({})).is_err());
}

#[test]
fn script_layer_switch_away_and_back_invalidates_the_captured_query_target() {
    let (mut app, retained, _) = fixture(Tool::HorizontalTypeMask);
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    let result = script(&mut app, json!([["layer.select", {"layer":background.0}], ["layer.select", {"layer":retained.0}], ["type.info", {}]]));
    assert_eq!(result["ok"], false);
    assert!(result["results"][2]["error"].as_str().unwrap().contains("not a type layer"));
    assert_eq!(app.session.active().unwrap().active_layer, Some(retained));
}

#[test]
fn background_enabled_scripts_keep_start_result_and_failure_plumbing() {
    let (mut app, retained, worker) = fixture(Tool::VerticalTypeMask);
    app.background_jobs = true;
    let result = script(&mut app, json!([["file.scripts.browse", {"steps":[["type.info", {}]]}]]));
    assert_eq!(result["ok"], true);
    assert!(result.get("pending").is_none(), "Scripts remain synchronous through Session::start");
    assert_eq!(result["results"][0]["result"]["results"][0]["result"]["layer"], worker.0);
    let failure = script(&mut app, json!([["type.info", {"layer":retained.0}]]));
    assert_eq!(failure["ok"], false);
    assert!(failure["results"][0]["error"].as_str().unwrap().contains("not a type layer"));
    assert!(app.session.execute("type.info", json!({})).is_err());
    assert_eq!(app.session.active().unwrap().active_layer, Some(retained));
}
