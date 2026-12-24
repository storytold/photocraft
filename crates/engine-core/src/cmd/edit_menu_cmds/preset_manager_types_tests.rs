//! #26023: the Preset Manager's Contours and Tools types. Contours lists the 12 standard contours in the pickers'
//! order, then the user's; Tools lists every tool preset. A rename, delete or move of a user contour or tool preset is
//! what the contour pickers and the Tool Presets panel show afterwards; the standard contours are not changed.

use serde_json::{Value, json};

use crate::Session;
use crate::presets::PresetsExt;

const CMD: &str = "edit.presets.presetManager";

const STANDARD: [&str; 12] = [
    "Linear",
    "Cone",
    "Cone - Inverted",
    "Cove - Deep",
    "Cove - Shallow",
    "Gaussian",
    "Half Round",
    "Ring",
    "Ring - Double",
    "Rolling Slope - Descending",
    "Rounded Steps",
    "Sawtooth 1",
];

fn names(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).unwrap()
}

fn manager(s: &mut Session, kind: &str) -> Vec<String> {
    names(&s.execute(CMD, json!({"kind": kind})).unwrap()[kind])
}

/// The user contours as the Layer Style contour pickers list them.
fn picker_contours(s: &mut Session) -> Vec<String> {
    let v = s.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

/// The tool presets as the Tool Presets panel lists them.
fn panel_presets(s: &mut Session) -> Vec<String> {
    let v = s.execute("tool.presets.list", json!({})).unwrap();
    v["presets"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
}

fn with_user_contours(user: &[&str]) -> Session {
    let mut s = crate::session();
    for name in user {
        s.execute("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": name})).unwrap();
    }
    s
}

#[test]
fn contours_list_the_standard_contours_then_the_users() {
    let mut s = with_user_contours(&["Hill", "Valley"]);
    let listed = manager(&mut s, "contours");
    assert_eq!(listed[..STANDARD.len()], STANDARD.map(String::from));
    assert_eq!(listed[STANDARD.len()..], ["Hill", "Valley"].map(String::from));
    // The whole list without a kind names both new types too.
    let all = s.execute(CMD, json!({})).unwrap();
    assert!(all.get("contours").is_some() && all.get("tools").is_some(), "{all}");
}

#[test]
fn user_contour_edits_reach_the_contour_pickers() {
    let mut s = with_user_contours(&["Hill", "Valley", "Ridge"]);
    let first = STANDARD.len();
    s.execute(CMD, json!({"action": "rename", "kind": "contours", "index": first, "newName": "Dune"})).unwrap();
    assert_eq!(picker_contours(&mut s), ["Dune", "Valley", "Ridge"]);
    s.execute(CMD, json!({"action": "move", "kind": "contours", "index": first + 2, "to": first})).unwrap();
    assert_eq!(picker_contours(&mut s), ["Ridge", "Dune", "Valley"]);
    s.execute(CMD, json!({"action": "delete", "kind": "contours", "index": first + 1})).unwrap();
    assert_eq!(picker_contours(&mut s), ["Ridge", "Valley"]);
    // A move never puts a user contour among the standard ones.
    s.execute(CMD, json!({"action": "move", "kind": "contours", "index": first + 1, "to": 0})).unwrap();
    assert_eq!(manager(&mut s, "contours")[first..], ["Valley", "Ridge"].map(String::from));
    // A rename can't take a standard contour's name, which alone selects that contour.
    s.execute(CMD, json!({"action": "rename", "kind": "contours", "index": first, "newName": "Cone"})).unwrap();
    assert_ne!(picker_contours(&mut s)[0], "Cone");
}

#[test]
fn the_standard_contours_are_not_changed() {
    let mut s = with_user_contours(&["Hill"]);
    let before = manager(&mut s, "contours");
    for request in [
        json!({"action": "rename", "kind": "contours", "index": 1, "newName": "Peak"}),
        json!({"action": "delete", "kind": "contours", "name": "Ring"}),
        json!({"action": "move", "kind": "contours", "index": 0, "to": 5}),
    ] {
        assert!(s.execute(CMD, request.clone()).is_err(), "{request}");
    }
    assert_eq!(manager(&mut s, "contours"), before);
    assert_eq!(picker_contours(&mut s), ["Hill"]);
}

#[test]
fn tools_list_every_tool_preset_and_edits_reach_the_tool_presets_panel() {
    let mut s = crate::session();
    let presets = panel_presets(&mut s);
    assert!(presets.len() >= 3, "{presets:?}");
    assert_eq!(manager(&mut s, "tools"), presets);

    s.execute(CMD, json!({"action": "rename", "kind": "tools", "index": 1, "newName": "Wide Frame"})).unwrap();
    let renamed = panel_presets(&mut s);
    assert_eq!(renamed[1], "Wide Frame");
    assert_eq!(renamed.len(), presets.len());

    s.execute(CMD, json!({"action": "move", "kind": "tools", "index": 1, "to": 0})).unwrap();
    assert_eq!(panel_presets(&mut s)[0], "Wide Frame");

    s.execute(CMD, json!({"action": "delete", "kind": "tools", "name": "Wide Frame"})).unwrap();
    let left = panel_presets(&mut s);
    assert!(!left.contains(&"Wide Frame".to_string()) && left.len() == presets.len() - 1, "{left:?}");
    assert_eq!(manager(&mut s, "tools"), left);
}

/// autocraft-bot: with Sort by Tool on, a move is refused (the next rename or delete would sort it back).
#[test]
fn a_tool_preset_move_is_refused_while_sort_by_tool_is_on() {
    let mut s = crate::session();
    let before = panel_presets(&mut s);
    s.presets_mut().tool_presets_sorted = true;
    let refused = s.execute(CMD, json!({"action": "move", "kind": "tools", "index": 1, "to": 0})).unwrap_err().to_string();
    assert!(refused.contains("Sort by Tool"), "{refused}");
    assert_eq!(panel_presets(&mut s), before, "nothing moved");
    s.presets_mut().tool_presets_sorted = false;
    s.execute(CMD, json!({"action": "move", "kind": "tools", "index": 1, "to": 0})).unwrap();
    assert_eq!(panel_presets(&mut s)[0], before[1], "moves again once Sort by Tool is off");
}

/// autocraft-bot: a loaded set can hold a name twice; a rename or delete changes the picked row, not the first of the name.
#[test]
fn an_edit_of_a_repeated_tool_preset_name_changes_the_picked_row() {
    use crate::presets::tools::ToolPreset;
    let mut s = crate::session();
    s.presets_mut().tool_presets =
        [("Twin", "brush"), ("Twin", "crop")].map(|(name, tool)| ToolPreset { name: name.into(), tool: tool.into(), options: json!({}) }).into();
    let rows = |s: &Session| s.presets().tool_presets.iter().map(|p| (p.name.clone(), p.tool.clone())).collect::<Vec<_>>();
    let row = |name: &str, tool: &str| (name.to_string(), tool.to_string());

    s.execute(CMD, json!({"action": "rename", "kind": "tools", "index": 1, "newName": "Other"})).unwrap();
    assert_eq!(rows(&s), [row("Twin", "brush"), row("Other", "crop")]);

    s.presets_mut().tool_presets[1].name = "Twin".into();
    s.execute(CMD, json!({"action": "delete", "kind": "tools", "index": 1})).unwrap();
    assert_eq!(rows(&s), [row("Twin", "brush")]);
}

/// CodeRabbit: a suffixed user contour name stays within the 255 characters a reload keeps, so the suffix cannot move to
/// the other contour.
#[test]
fn a_renamed_contour_keeps_its_suffixed_name_within_the_limit() {
    let long = "a".repeat(255);
    let mut s = with_user_contours(&[long.as_str(), "Short"]);
    let first = STANDARD.len();
    s.execute(CMD, json!({"action": "rename", "kind": "contours", "index": first + 1, "newName": long})).unwrap();
    let listed = manager(&mut s, "contours");
    let (a, b) = (&listed[first], &listed[first + 1]);
    assert_ne!(a, b);
    assert!(a.chars().count() <= 255 && b.chars().count() <= 255, "{} and {} characters", a.chars().count(), b.chars().count());
    assert!(b.ends_with(" 2"), "{b}");
}
