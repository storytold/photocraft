//! #27592: applying, clearing, changing and redefining a character style have the reference
//! application's names in History.

use photocraft_doc::text::CharStyle;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

/// A document with the selected type layer "Hello world" (12 pt), and the style "Loose" (20 pt).
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let layer = add_type(&mut s, "Hello world");
    let style = s.execute("type.characterStyle.new", json!({"name": "Loose", "attrs": {"size": 20}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    (s, layer, style)
}

fn add_type(s: &mut Session, text: &str) -> u64 {
    s.execute("type.create", json!({"x": 10, "y": 50, "text": text, "size": 12})).unwrap()["layer"].as_u64().unwrap()
}

/// The layer in the style, with a local italic on it: what Clear Override and Redefine act on.
fn overridden() -> (Session, u64, u64) {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "italic": true})).unwrap();
    (s, layer, style)
}

fn entries(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

/// Runs `cmd` and returns the names of the states it added.
fn names(s: &mut Session, cmd: &str, p: Value) -> Vec<String> {
    let before = entries(s);
    s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    let after = entries(s);
    assert_eq!(after[..before.len()], before[..], "{cmd} keeps the states before it");
    after[before.len()..].to_vec()
}

fn text(s: &Session, layer: u64) -> TextLayer {
    match &s.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

fn first_run(s: &Session, layer: u64) -> CharStyle {
    text(s, layer).char_runs()[0].style.clone()
}

/// The attributes the style itself holds.
fn attrs(s: &Session, style: u64) -> Value {
    json!(s.active().unwrap().doc.text_styles.char_style(u32::try_from(style).unwrap()).unwrap().attrs)
}

#[test]
fn applying_a_named_style_to_the_selected_type_layer_is_apply_named_character_style() {
    let (mut s, layer, style) = session();
    assert_eq!(names(&mut s, "type.characterStyle.apply", json!({"id": style})), ["Apply named Character Style"]);
    assert_eq!(first_run(&s, layer).size_pt, 20.0);
    assert_eq!(names(&mut s, "type.characterStyle.apply", json!({"id": style, "clearOverrides": true})), ["Apply named Character Style"]);
}

#[test]
fn a_click_on_none_or_several_layers_keeps_the_name_it_had() {
    let (mut s, layer, style) = session();
    let other = add_type(&mut s, "Second");
    // Both are selected, and the command without a target takes the selected type layers.
    s.execute("layer.select", json!({"layer": layer, "mode": "add"})).unwrap();
    assert_eq!(names(&mut s, "type.characterStyle.apply", json!({"id": style})), ["Apply Character Style"]);
    assert_eq!((first_run(&s, layer).size_pt, first_run(&s, other).size_pt), (20.0, 20.0));
    assert_eq!(names(&mut s, "type.characterStyle.apply", json!({"id": 0, "layer": layer})), ["Apply Character Style"]);
    assert_eq!(names(&mut s, "type.characterStyle.apply", json!({"id": null, "layer": layer})), ["Apply Character Style"]);
}

#[test]
fn clear_override_is_clear_character_overrides() {
    let (mut s, layer, style) = overridden();
    assert!(first_run(&s, layer).italic);
    assert_eq!(names(&mut s, "type.characterStyle.clearOverride", json!({})), ["Clear Character Overrides"]);
    let run = first_run(&s, layer);
    assert_eq!((run.italic, run.size_pt, run.style_sheet), (false, 20.0, Some(style as u32)));

    // Two runs of different styles.
    let second = s.execute("type.characterStyle.new", json!({"attrs": {"size": 30}, "fromSelection": false})).unwrap()["id"].clone();
    s.execute("type.characterStyle.apply", json!({"id": second, "layer": layer, "range": [6, 11]})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "italic": true})).unwrap();
    assert_eq!(names(&mut s, "type.characterStyle.clearOverride", json!({"layer": layer})), ["Clear Character Overrides"]);
    let runs: Vec<(f32, bool)> = text(&s, layer).char_runs().iter().map(|r| (r.style.size_pt, r.style.italic)).collect();
    assert_eq!(runs, [(20.0, false), (30.0, false)]);
}

#[test]
fn changing_a_style_the_active_type_layer_uses_is_modify_named_character_style() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer, "range": [6, 11]})).unwrap();
    assert_eq!(names(&mut s, "type.characterStyle.set", json!({"id": style, "attrs": {"size": 40}})), ["Modify named Character Style"]);
    let sizes: Vec<f32> = text(&s, layer).char_runs().iter().map(|r| r.style.size_pt).collect();
    assert_eq!(sizes, [12.0, 40.0], "one styled part of the layer is enough");
}

#[test]
fn changing_a_style_only_another_layer_uses_keeps_the_name_it_had() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    add_type(&mut s, "Second");
    assert_eq!(names(&mut s, "type.characterStyle.set", json!({"id": style, "attrs": {"size": 40}})), ["Style Options"]);
    assert_eq!(first_run(&s, layer).size_pt, 40.0);
}

/// A script's coalesce key joins changes in one state, which keeps the name of its first.
#[test]
fn a_change_that_joins_an_earlier_state_does_not_rename_it() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    add_type(&mut s, "Second");
    let used = s.execute("type.characterStyle.new", json!({"attrs": {"size": 30}, "fromSelection": false})).unwrap()["id"].clone();
    s.execute("type.characterStyle.apply", json!({"id": used})).unwrap();
    assert_eq!(names(&mut s, "type.characterStyle.set", json!({"id": style, "attrs": {"size": 40}, "coalesce": "k"})), ["Style Options"]);
    assert!(names(&mut s, "type.characterStyle.set", json!({"id": used, "attrs": {"size": 50}, "coalesce": "k"})).is_empty());
    assert_eq!(entries(&s).last().unwrap(), "Style Options");
}

#[test]
fn redefine_clears_the_overrides_and_then_modifies_the_style() {
    let (mut s, layer, style) = overridden();
    let before = (text(&s, layer), attrs(&s, style));
    assert_eq!(names(&mut s, "type.characterStyle.redefine", json!({})), ["Clear Character Overrides", "Modify named Character Style"]);
    let after = (text(&s, layer), attrs(&s, style));
    assert_eq!(after.0, before.0, "the text looks as before");
    assert_eq!((before.1.get("italic"), after.1["italic"].clone()), (None, json!(true)), "the style took the italic");

    // One Undo: the text has the style without its overrides, and the style is unchanged.
    assert!(s.undo());
    let run = first_run(&s, layer);
    assert_eq!((run.italic, run.size_pt, run.style_sheet), (false, 20.0, Some(style as u32)));
    assert_eq!(attrs(&s, style), before.1);
    let between = (text(&s, layer), attrs(&s, style));

    // The second restores the text as it was, and Redo goes forward through both states.
    assert!(s.undo());
    assert_eq!((text(&s, layer), attrs(&s, style)), before);
    assert!(s.redo());
    assert_eq!((text(&s, layer), attrs(&s, style)), between);
    assert!(s.redo());
    assert_eq!((text(&s, layer), attrs(&s, style)), after);
}

/// Text in another style can redefine this one: the first state already puts it in the style.
#[test]
fn redefining_another_style_from_the_text_goes_through_the_same_two_states() {
    let (mut s, layer, style) = overridden();
    let other = s.execute("type.characterStyle.new", json!({"name": "Other", "attrs": {"size": 30}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    let shown = first_run(&s, layer);
    assert_eq!(names(&mut s, "type.characterStyle.redefine", json!({"id": other})), ["Clear Character Overrides", "Modify named Character Style"]);
    assert_eq!(first_run(&s, layer), CharStyle { style_sheet: Some(other as u32), ..shown }, "the text looks as before");
    assert!(s.undo());
    let run = first_run(&s, layer);
    assert_eq!((run.size_pt, run.italic, run.style_sheet), (30.0, false, Some(other as u32)));
    assert!(s.undo());
    assert_eq!(first_run(&s, layer).style_sheet, Some(style as u32));
}

/// One run can span paragraphs whose styles differ. The style takes what the text of the first one adds to it, and
/// whatever the text of the others adds besides stays on them.
#[test]
fn a_run_over_paragraphs_of_different_styles_keeps_the_overrides_the_style_did_not_take() {
    let (mut s, layer, _) = session();
    s.execute("type.edit", json!({"layer": layer, "text": "One\nTwo"})).unwrap();
    let big = s.execute("type.paragraphStyle.new", json!({"attrs": {"size": 30}, "fromSelection": false})).unwrap()["id"].clone();
    s.execute("type.paragraphStyle.apply", json!({"id": big, "layer": layer, "range": [4, 7]})).unwrap();
    let named = s.execute("type.characterStyle.new", json!({"attrs": {}, "fromSelection": false})).unwrap()["id"].clone();
    s.execute("type.characterStyle.apply", json!({"id": named, "layer": layer})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "size": 12, "italic": true})).unwrap();
    let looks = |s: &Session| text(s, layer).char_runs().iter().map(|r| (r.style.size_pt, r.style.italic)).collect::<Vec<_>>();
    assert_eq!(looks(&s), [(12.0, true)], "one run over both paragraphs");
    let before = text(&s, layer);
    assert_eq!(names(&mut s, "type.characterStyle.redefine", json!({})), ["Clear Character Overrides", "Modify named Character Style"]);
    assert_eq!(text(&s, layer), before, "the text looks as before");
    assert!(s.undo());
    assert_eq!(looks(&s), [(12.0, false), (30.0, false)], "the first state shows the text without its overrides");
}

/// Without anything to take, Redefine was not measured: it stays the one state it was.
#[test]
fn redefine_from_text_without_overrides_stays_one_state() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    assert_eq!(names(&mut s, "type.characterStyle.redefine", json!({})), ["Redefine Character Style"]);
}

/// An empty layer has no text that could let go of its overrides first.
#[test]
fn redefine_from_an_empty_layer_stays_one_state() {
    let (mut s, layer, style) = overridden();
    s.execute("type.edit", json!({"layer": layer, "text": ""})).unwrap();
    assert!(first_run(&s, layer).italic, "the layer keeps the italic for the next text");
    assert_eq!(names(&mut s, "type.characterStyle.redefine", json!({"layer": layer})), ["Redefine Character Style"]);
    assert_eq!(attrs(&s, style)["italic"], json!(true));
}

/// The reply counts the layers whose text is another one now. The sampled text keeps its look, the style takes it over.
#[test]
fn redefine_counts_the_layers_whose_text_changes() {
    let (mut s, layer, style) = overridden();
    let other = add_type(&mut s, "Second");
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": other})).unwrap();
    let reply = s.execute("type.characterStyle.redefine", json!({"layer": layer})).unwrap();
    assert!(first_run(&s, other).italic);
    assert_eq!(reply["layers"], 1);
}

/// The second step has nothing to change here; the layer still went from one style to the other.
#[test]
fn redefining_a_style_that_already_looks_like_the_text_counts_the_layer() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
    let twin = s.execute("type.characterStyle.new", json!({"attrs": {"size": 20}, "fromSelection": false})).unwrap()["id"].clone();
    let reply = s.execute("type.characterStyle.redefine", json!({"id": twin, "layer": layer})).unwrap();
    assert_eq!(reply["layers"], 1);
    assert_eq!(json!(first_run(&s, layer).style_sheet), twin);
}

#[test]
fn a_redefine_that_is_refused_changes_neither_history_nor_text() {
    let (mut s, layer, style) = overridden();
    let before = (entries(&s), text(&s, layer), attrs(&s, style));
    s.execute("type.characterStyle.redefine", json!({"id": 99})).unwrap_err();
    // Text without a style has none to redefine.
    let plain = add_type(&mut s, "Plain");
    let states = entries(&s);
    s.execute("type.characterStyle.redefine", json!({"layer": plain})).unwrap_err();
    assert_eq!(entries(&s), states);
    assert!(s.undo());
    assert_eq!((entries(&s)[..before.0.len()].to_vec(), text(&s, layer), attrs(&s, style)), before);
}

/// Not measured inside a text edit either: Clear Override as its first step.
#[test]
fn clear_override_in_a_text_edit_keeps_its_name() {
    let (mut s, layer, _) = overridden();
    let edit = json!({"layer": layer, "range": [0, 5], "coalesce": "type-1"});
    assert_eq!(names(&mut s, "type.characterStyle.clearOverride", edit), ["Clear Override"]);
}

/// Not measured inside a text edit: Redefine stays one state there and joins the edit's own.
#[test]
fn redefine_in_a_text_edit_stays_one_state() {
    let edit = |layer: u64| json!({"layer": layer, "range": [0, 5], "coalesce": "type-1"});
    let (mut s, layer, _) = overridden();
    assert_eq!(names(&mut s, "type.characterStyle.redefine", edit(layer)), ["Redefine Character Style"]);
    s.execute("type.edit", json!({"layer": layer, "text": "Hello there", "coalesce": "type-1"})).unwrap();
    assert_eq!(entries(&s).last().unwrap(), "Redefine Character Style");
    let (mut s, layer, _) = overridden();
    s.execute("type.edit", json!({"layer": layer, "text": "Hello there", "coalesce": "type-1"})).unwrap();
    assert!(names(&mut s, "type.characterStyle.redefine", edit(layer)).is_empty(), "part of the edit's state");
    assert_eq!(entries(&s).last().unwrap(), "Edit Type Layer");
}

/// The commands and parameters of an action recorded before the change. Playing it is one state, or
/// with Create Single History State off the states of its steps.
#[test]
fn a_recorded_action_with_the_old_commands_still_plays() {
    let steps = [
        "Apply named Character Style",
        "Set Character Style",
        "Clear Character Overrides",
        "Modify named Character Style",
        "Set Character Style",
        "Clear Character Overrides",
        "Modify named Character Style",
    ];
    for (single, states) in [(true, &["Action: Recorded"][..]), (false, &steps[..])] {
        play_recorded_action(single, states);
    }
}

fn play_recorded_action(single: bool, states: &[&str]) {
    let (mut s, layer, style) = session();
    s.execute("actions.setHistory", json!({"singleState": single})).unwrap();
    let recorded = [
        ("type.characterStyle.apply", json!({"id": style, "clearOverrides": false})),
        ("type.setStyle", json!({"italic": true})),
        ("type.characterStyle.redefine", json!({"id": style})),
        ("type.setStyle", json!({"underline": true})),
        ("type.characterStyle.clearOverride", json!({})),
        ("type.characterStyle.set", json!({"id": style, "attrs": {"size": 40}})),
    ];
    let action = Action::new("Recorded", recorded.into_iter().map(|(cmd, p)| ActionStep::new(cmd, p)).collect());
    s.actions_mut().list.push(action).unwrap();
    let before = entries(&s).len();
    let played = s.execute("actions.play", json!({"action": "Recorded"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert_eq!(entries(&s)[before..], *states, "single state {single}");
    let run = first_run(&s, layer);
    assert_eq!((run.size_pt, run.italic, run.underline, run.style_sheet), (40.0, true, false, Some(style as u32)));
}

/// Not measured on text in Basic Paragraph (#31558).
#[test]
fn paragraph_style_steps_keep_their_names() {
    let (mut s, layer, _) = session();
    let id = s.execute("type.paragraphStyle.new", json!({"attrs": {"align": "center"}, "fromSelection": false})).unwrap()["id"].clone();
    s.execute("type.paragraphStyle.apply", json!({"id": id, "layer": layer})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.apply", json!({"id": 0, "layer": layer})), ["Apply Paragraph Style"]);
    assert_eq!(names(&mut s, "type.paragraphStyle.set", json!({"id": 0, "attrs": {"align": "right"}})), ["Style Options"]);
    s.execute("type.setStyle", json!({"layer": layer, "align": "left"})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.redefine", json!({"id": 0, "layer": layer})), ["Redefine Paragraph Style"]);
    s.execute("type.setStyle", json!({"layer": layer, "align": "center"})).unwrap();
    assert_eq!(names(&mut s, "type.paragraphStyle.clearOverride", json!({"layer": layer})), ["Clear Override"]);
}
