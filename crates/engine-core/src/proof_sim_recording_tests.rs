//! 32-bit Preview Options in recorded actions (#27409).

use serde_json::{Value, json};

use super::HdrPreview;
use crate::Session;
use crate::actions_cmds::{ActionStep, ActionsExt};
use crate::color_cmds::ColorExt;

const CMD: &str = "view.thirtyTwoBitPreviewOptions";

fn new_doc(s: &mut Session, depth: u32) {
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
}

/// The active document's preview, where one was set.
fn preview(s: &Session) -> Option<HdrPreview> {
    s.color().hdr.get(&s.active().unwrap().doc.id).copied()
}

/// The steps `run` leaves in an action recorded around it, as the action "Preview".
fn record(s: &mut Session, run: impl FnOnce(&mut Session)) -> Vec<ActionStep> {
    s.execute("actions.record", json!({"name": "Preview"})).unwrap();
    run(s);
    s.execute("actions.stop", json!({})).unwrap();
    s.actions().list.actions().iter().find(|a| a.name == "Preview").unwrap().steps.clone()
}

fn play(s: &mut Session) -> Value {
    s.execute("actions.play", json!({"action": "Preview"})).unwrap()
}

#[test]
fn a_recorded_step_sets_all_three_values_on_another_document() {
    let mut s = crate::session();
    new_doc(&mut s, 32);
    s.execute(CMD, json!({"gamma": 1.5})).unwrap();
    // Method and Gamma are left out: the step takes the ones the document has.
    let steps = record(&mut s, |s| {
        s.execute(CMD, json!({"exposure": 2})).unwrap();
    });
    assert_eq!(steps, [ActionStep::new(CMD, json!({"method": "exposureGamma", "exposure": 2.0, "gamma": 1.5}))]);
    let recorded = preview(&s).unwrap();

    new_doc(&mut s, 32);
    s.execute(CMD, json!({"method": "highlightCompression", "exposure": -3, "gamma": 4})).unwrap();
    let played = play(&mut s);
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(preview(&s), Some(recorded));
}

#[test]
fn a_highlight_compression_step_records_and_plays_its_method() {
    let mut s = crate::session();
    new_doc(&mut s, 32);
    let steps = record(&mut s, |s| {
        s.execute(CMD, json!({"method": "highlightCompression"})).unwrap();
    });
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].params["method"], "highlightCompression");

    new_doc(&mut s, 32);
    play(&mut s);
    assert!(preview(&s).unwrap().highlight_compression);
}

#[test]
fn the_step_fails_on_a_document_that_is_not_32_bit() {
    let mut s = crate::session();
    new_doc(&mut s, 32);
    record(&mut s, |s| {
        s.execute(CMD, json!({"exposure": 2})).unwrap();
    });
    for depth in [8, 16] {
        new_doc(&mut s, depth);
        let played = play(&mut s);
        assert_eq!(played["ran"], 0, "{depth}-bit: {played}");
        assert!(played["failed"]["error"].as_str().is_some_and(|e| e.contains("32-bit documents")), "{depth}-bit: {played}");
        assert_eq!(preview(&s), None);
    }
}

#[test]
fn a_refused_command_records_nothing() {
    let mut s = crate::session();
    new_doc(&mut s, 32);
    let steps = record(&mut s, |s| {
        s.execute(CMD, json!({"method": "nope"})).unwrap_err();
        new_doc(s, 8);
        s.execute(CMD, json!({"exposure": 2})).unwrap_err();
        s.execute("select.all", json!({})).unwrap();
    });
    let ids: Vec<&str> = steps.iter().map(|step| step.command.as_str()).collect();
    assert_eq!(ids, ["file.new", "select.all"]);
}

/// Save Actions keeps the step as a PhotoCraft library event, and reports it left out where only
/// events other applications know may be written.
#[test]
fn a_saved_action_set_keeps_the_step() {
    let mut s = crate::session();
    new_doc(&mut s, 32);
    let steps = record(&mut s, |s| {
        s.execute(CMD, json!({"exposure": 2, "gamma": 1.5})).unwrap();
    });
    let saved = s.execute("actions.save", json!({"action": "Preview"})).unwrap();
    let left_out = s.execute("actions.save", json!({"action": "Preview", "skipUnsupported": true})).unwrap();
    assert_eq!(left_out["skipped"][0]["id"], CMD, "{left_out}");

    let mut other = crate::session();
    other.execute("actions.load", json!({"data": saved["data"]})).unwrap();
    let loaded = other.actions().list.actions().iter().find(|a| a.name == "Preview").unwrap();
    assert_eq!(loaded.steps, steps);
}
