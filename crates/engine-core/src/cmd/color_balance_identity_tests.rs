use super::*;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

const COMMAND: &str = "image.adjustments.colorBalance";

fn session_with_pixels() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    // Painted directly, since Edit › Fill lives in photocraft-engine-paint.
    s.edit("brown fill", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[0.565, 0.376, 0.251, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn zero_color_balance_preserves_document_revision_and_redo() {
    let mut s = session_with_pixels();
    let fade = crate::commands::find("edit.fade").unwrap();
    // A fadeable step for Edit › Fade (Edit › Fill, which would give one, lives in photocraft-engine-paint).
    s.execute(COMMAND, json!({"shadows": [38, 0, 0], "preserveLuminosity": false})).unwrap();
    assert!((fade.enabled)(&s).is_ok());
    s.execute(COMMAND, json!({})).unwrap();
    assert!((fade.enabled)(&s).is_ok());
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    let before = s.active().unwrap();
    let doc = before.doc.clone();
    let revision = before.revision;
    let history = before.history.past_len();
    assert!(before.history.can_redo());
    assert!((fade.enabled)(&s).is_err());

    for params in [
        json!({}),
        json!({"shadows": [0, 0, 0], "midtones": [0, 0, 0], "highlights": [0, 0, 0]}),
        json!({"shadows": [0, -0.0, 0], "midtones": [0, 0, 0], "highlights": [0, 0, 0], "preserveLuminosity": false}),
    ] {
        assert_eq!(s.execute(COMMAND, params).unwrap(), Value::Null);
        let after = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&after.doc, &doc));
        assert_eq!(after.revision, revision);
        assert_eq!(after.history.past_len(), history);
        assert!(after.history.can_redo());
        assert!((fade.enabled)(&s).is_err());
    }
}

#[test]
fn nonzero_color_balance_records_one_named_edit_for_each_tone() {
    for tone in ["shadows", "midtones", "highlights"] {
        let mut s = session_with_pixels();
        let history = s.active().unwrap().history.past_len();
        s.execute(COMMAND, json!({(tone): [38, 0, 0], "preserveLuminosity": false})).unwrap();
        let after = s.active().unwrap();
        assert_eq!(after.history.past_len(), history + 1);
        assert_eq!(after.history.entries().last().map(String::as_str), Some("Color Balance"));
    }
}

#[test]
fn zero_color_balance_keeps_parameter_and_layer_validation() {
    let mut s = session_with_pixels();
    let history = s.active().unwrap().history.past_len();
    for params in [json!({"midtones": [0, 0]}), json!({"preserveLuminosity": 1}), json!({"layer": "Missing Layer"})] {
        assert!(s.execute(COMMAND, params).is_err());
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    let history = s.active().unwrap().history.past_len();
    assert!(s.execute(COMMAND, json!({})).unwrap_err().to_string().contains("locked"));
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn zero_color_balance_preserves_smart_filter_channel_and_action_edits() {
    for (case, setup, adjust, params) in [
        ("Smart Filter", "layer.smartObjects.convertToSmartObject", COMMAND, json!({})),
        ("alpha channel", "channel.new", COMMAND, json!({"target": {"channel": 0}})),
        ("Actions playback", "", "actions.play", json!({"action": "Neutral adjustment"})),
    ] {
        let mut s = session_with_pixels();
        if !setup.is_empty() {
            s.execute(setup, json!({})).unwrap();
        }
        if adjust == "actions.play" {
            s.execute("actions.setHistory", json!({"singleState": false})).unwrap();
            s.actions_mut().list.push(Action::new("Neutral adjustment", vec![ActionStep::new(COMMAND, json!({}))])).unwrap();
        }
        let history = s.active().unwrap().history.past_len();
        s.execute(adjust, params).unwrap_or_else(|error| panic!("{case}: {error}"));
        let after = s.active().unwrap();
        assert_eq!(after.history.past_len(), history + 1, "{case}");
        if setup == "layer.smartObjects.convertToSmartObject" {
            let layer = after.doc.layer(after.active_layer.unwrap()).unwrap();
            let LayerContent::Smart(smart) = &layer.content else { panic!("expected smart object") };
            assert_eq!(smart.smart_filters.last().unwrap().command, COMMAND);
        }
    }
}

#[test]
fn zero_color_balance_refuses_a_layer_mask_without_editing_it() {
    let mut s = session_with_pixels();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let before = s.active().unwrap();
    let doc = before.doc.clone();
    let history = before.history.past_len();
    let err = s.execute(COMMAND, json!({"target": "mask"})).unwrap_err();
    assert!(matches!(err, crate::EngineError::Disabled(ref id, ref reason)
        if id == COMMAND && reason == super::adjust_cmds::COLOR_BALANCE_UNAVAILABLE));
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &after.doc), "no document or mask pixels changed");
    assert_eq!(after.history.past_len(), history);
}
