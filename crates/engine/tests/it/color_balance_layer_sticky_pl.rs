//! #25599: the Color Balance checkbox is shared across documents and commands in a session.
use photocraft_doc::{Adjustment, LayerContent, LayerId};
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

const NEW: &str = "layer.newAdjustmentLayer.colorBalance";
const EDIT: &str = "layer.setAdjustment";
const IMAGE: &str = "image.adjustments.colorBalance";

fn document() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("edit.fill", json!({"color":"#9b5030"})).unwrap();
    let pixel = s.active().unwrap().active_layer.unwrap();
    (s, pixel)
}

/// The newly created layer's identity and checkbox, also verifying its tone defaults.
fn create(s: &mut Session, params: Value) -> (LayerId, bool) {
    let id = LayerId(s.execute(NEW, params).unwrap()["layer"].as_u64().unwrap());
    let layer = s.active().unwrap().doc.layer(id).unwrap();
    let LayerContent::Adjustment(Adjustment::ColorBalance { shadows, midtones, highlights, preserve_luminosity }) = &layer.content else {
        panic!("expected a Color Balance layer")
    };
    assert!([shadows, midtones, highlights].into_iter().flatten().all(|v| *v == 0.0), "new layers have neutral tones");
    (id, *preserve_luminosity)
}

#[test]
fn new_layers_recall_the_last_changed_checkbox_and_keep_neutral_tones() {
    let (mut s, _) = document();
    let (first, on) = create(&mut s, json!({}));
    assert!(on, "fresh session starts checked");
    s.execute(EDIT, json!({"layer":first.0, "shadows":[15, -20, 10], "preserveLuminosity":false})).unwrap();
    let (second, on) = create(&mut s, json!({}));
    assert!(!on);
    let (explicit, on) = create(&mut s, json!({"preserveLuminosity":true}));
    assert!(on, "an explicit creation wins");
    s.execute(EDIT, json!({"layer":explicit.0, "midtones":[10, 0, 0]})).unwrap();
    assert!(s.execute(EDIT, json!({"layer":second.0, "preserveLuminosity":true, "highlights":[0, 0]})).is_err());
    assert!(!create(&mut s, json!({})).1, "an explicit creation, tone edits and rejected edits do not replace the choice");
    // Resetting an older layer which was explicitly created checked keeps the session choice.
    s.execute(EDIT, json!({"layer":explicit.0, "preserveLuminosity":true, "shadows":[0,0,0], "midtones":[0,0,0], "highlights":[0,0,0]})).unwrap();
    assert!(!create(&mut s, json!({"preserveLuminosity":null})).1);
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let (other, on) = create(&mut s, json!({}));
    assert!(!on, "the choice also applies to a new document in the same session");
    s.execute(EDIT, json!({"layer":other.0, "preserveLuminosity":true})).unwrap();
    assert!(create(&mut s, json!({})).1);
    assert!(create(&mut document().0, json!({})).1);
}

#[test]
fn confirmed_destructive_operations_also_set_the_layer_default() {
    let (mut s, pixel) = document();
    let before = s.active().unwrap().history.past_len();
    s.execute(IMAGE, json!({"preserveLuminosity":false})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before, "neutral Color Balance keeps its identity behavior");
    assert!(!create(&mut s, json!({})).1);
    s.select_layer(pixel).unwrap();
    assert!(s.execute(IMAGE, json!({"preserveLuminosity":true, "midtones":[0, 0]})).is_err());
    assert!(!create(&mut s, json!({})).1, "a failed image adjustment does not replace the choice");
    s.select_layer(pixel).unwrap();
    s.execute(IMAGE, json!({"preserveLuminosity":true, "midtones":[15, 0, 0]})).unwrap();
    assert!(create(&mut s, json!({})).1);
}

#[test]
fn editing_a_color_balance_smart_filter_sets_the_layer_default() {
    let (mut s, _) = document();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(IMAGE, json!({"preserveLuminosity":true, "midtones":[15, 0, 0]})).unwrap();
    assert!(create(&mut s, json!({})).1);
    let smart = s.active().unwrap().doc.layers.iter().find(|l| matches!(l.content, LayerContent::Smart(_))).unwrap().id;
    s.execute("layer.smartFilter.setParams", json!({"layer":smart.0, "index":0, "params":{"preserveLuminosity":false}, "replace":true})).unwrap();
    assert!(!create(&mut s, json!({})).1, "confirming a Smart Filter edit updates the shared choice");
    s.execute("layer.smartFilter.setParams", json!({"layer":smart.0, "index":0, "params":{"midtones":[5, 0, 0]}})).unwrap();
    assert!(!create(&mut s, json!({})).1, "an edit without the checkbox leaves the choice alone");
    // Another layer's checkbox change is the session's; resending the filter's own value does not take it back.
    let other = create(&mut s, json!({})).0;
    s.execute(EDIT, json!({"layer":other.0, "preserveLuminosity":true})).unwrap();
    assert!(create(&mut s, json!({})).1);
    s.execute("layer.smartFilter.setParams", json!({"layer":smart.0, "index":0, "params":{"preserveLuminosity":false, "midtones":[1, 0, 0]}, "replace":true}))
        .unwrap();
    assert!(create(&mut s, json!({})).1, "the filter's checkbox was already unchecked, so the choice stays");
}

#[test]
fn action_playback_keeps_the_checked_default_for_steps_without_the_checkbox() {
    let (mut s, _) = document();
    s.actions_mut().list.push(Action::new("Balance", vec![ActionStep::new(NEW, json!({}))])).unwrap();
    let (first, _) = create(&mut s, json!({}));
    s.execute(EDIT, json!({"layer":first.0, "preserveLuminosity":false})).unwrap();
    assert!(!create(&mut s, json!({})).1);
    let played = s.execute("actions.play", json!({"action": "Balance"})).unwrap();
    assert_eq!(played["ran"], 1);
    let played = s.active().unwrap().active_layer.unwrap();
    let LayerContent::Adjustment(Adjustment::ColorBalance { preserve_luminosity, .. }) = &s.active().unwrap().doc.layer(played).unwrap().content else {
        panic!("expected the played step's Color Balance layer")
    };
    assert!(*preserve_luminosity, "playback does not depend on the session's checkbox choice");
}

#[test]
fn a_recorded_layer_plays_back_with_the_checkbox_it_was_created_with() {
    let (mut s, _) = document();
    let (first, _) = create(&mut s, json!({}));
    s.execute(EDIT, json!({"layer":first.0, "preserveLuminosity":false})).unwrap();
    s.execute("actions.record", json!({"name": "Recorded"})).unwrap();
    assert!(!create(&mut s, json!({})).1, "recording creates it from the session choice");
    s.execute("actions.stop", json!({})).unwrap();
    s.execute(EDIT, json!({"layer":first.0, "preserveLuminosity":true})).unwrap();
    let played = s.execute("actions.play", json!({"action": "Recorded"})).unwrap();
    assert_eq!(played["ran"], 1);
    let played = s.active().unwrap().active_layer.unwrap();
    let LayerContent::Adjustment(Adjustment::ColorBalance { preserve_luminosity, .. }) = &s.active().unwrap().doc.layer(played).unwrap().content else {
        panic!("expected the played step's Color Balance layer")
    };
    assert!(!*preserve_luminosity, "the step carries the checkbox the recorded layer received");
}

#[test]
fn script_steps_take_the_session_choice_like_direct_commands() {
    let (mut s, _) = document();
    let (first, _) = create(&mut s, json!({}));
    s.execute(EDIT, json!({"layer":first.0, "preserveLuminosity":false})).unwrap();
    let ran =
        s.execute("file.scripts.browse", json!({"steps": [{"command": NEW, "params": {}}, {"command": NEW, "params": {"preserveLuminosity": true}}]})).unwrap();
    assert_eq!(ran["ok"], true, "{ran}");
    let layers: Vec<bool> = s
        .active()
        .unwrap()
        .doc
        .layers
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Adjustment(Adjustment::ColorBalance { preserve_luminosity, .. }) => Some(*preserve_luminosity),
            _ => None,
        })
        .collect();
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[1..], [false, true], "an omitted checkbox follows the session, an explicit one wins");
}
