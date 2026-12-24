//! #25170: Edit › Keyboard Shortcuts › Taskspaces lists the keys used inside Select and Mask and Content-Aware Fill,
//! filed under Tools and Properties and Tool Options, and a key given there is saved for that workspace and clashes only
//! with that workspace's keys. Apply to All Commands, offered for Tools and Taskspaces and kept after Cancel, gives a
//! tool's key to the same tool in every workspace, naming the workspace keys it takes. Headless,
//! `edit.keyboardShortcuts` does the same with `applyToAll`.

use craft::keymap::{CommandDef, CommandRef};
use craft::ui::contract::CommandSet;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable as _, by};
use photocraft_engine::prefs::taskspaces::{PROPERTIES_SECTION, TASKSPACE_KEYS, TOOLS_SECTION};
use serde_json::json;

use super::shortcut_capture_tests::{harness, tap};
use super::shortcuts::{MENU_AREA, TASKSPACES_AREA, TOOL_AREA, category_of, search, set_area};
use crate::PhotocraftApp;

const TICK: &str = "Apply to All Commands";
const IN_USE: &str = "If you continue, you will change these shortcuts already in use:";

fn label(n: &egui_kittest::Node<'_>) -> String {
    n.accesskit_node().label().map(|l| l.to_string()).unwrap_or_default()
}

fn open(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    h.run_steps(5);
}

fn choose(h: &mut Harness<'_, Box<PhotocraftApp>>, key: &str) {
    let ctx = h.ctx.clone();
    set_area(h.state_mut(), &ctx, key).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

/// Types `text` in the search field, so the rows it finds are on screen.
fn find(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    let ctx = h.ctx.clone();
    search(h.state_mut(), &ctx, text).unwrap_or_else(|e| panic!("search {text}: {e}"));
    h.run_steps(3);
}

/// Clicks the shortcut cell named `cell` ("Hand Tool: H", the first such row on screen) and taps `key`, which then
/// waits in the cell.
fn press(h: &mut Harness<'static, Box<PhotocraftApp>>, cell: &str, key: Key) {
    h.query_all(by()).find(|n| label(n) == cell).unwrap_or_else(|| panic!("the list shows the cell {cell}: {:?}", texts(h))).click();
    h.run_steps(2);
    tap(h, key, Modifiers::NONE);
}

/// Presses Accept on the waiting key.
fn accept(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    h.query_all(by().role(Role::Button)).find(|n| label(n) == "Accept").expect("Accept is offered").click();
    h.run_steps(3);
}

fn keys(app: &PhotocraftApp, id: &str) -> Vec<String> {
    let session = app.prefs_rt.shortcuts.as_ref().expect("the dialog is open");
    session.keymap.bindings(&CommandRef::new(id)).iter().map(ToString::to_string).collect()
}

fn tick(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Option<bool> {
    h.run_steps(2);
    h.query_all(by().role(Role::CheckBox)).find(|n| label(n).starts_with(TICK)).map(|n| n.accesskit_node().toggled() == Some(Toggled::True))
}

fn click_tick(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    h.query_all(by().role(Role::CheckBox)).find(|n| label(n).starts_with(TICK)).expect("the tick is shown").click();
    h.run_steps(3);
}

fn texts(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.query_all(by()).map(|n| label(&n)).filter(|l| !l.is_empty()).collect()
}

/// The workspace keys' table is the one the workspaces register: same ids, names, scopes and default keys. A key a
/// craft-libs update adds or moves shows up here before the dialog lists a stale row.
#[test]
fn the_table_is_the_workspaces_registered_keys() {
    let registered: Vec<CommandDef> =
        [craft::imaging::ui::select_mask::SelectMaskCommands::defs(), craft::imaging::ui::MaskViewKeys::defs(), craft::imaging::ui::fill::FillCommands::defs()]
            .into_iter()
            .flat_map(|defs| defs.expect("the set's definitions"))
            .collect();
    let ids: Vec<&str> = registered.iter().map(|d| d.command.id.as_str()).collect();
    let ours: Vec<&str> = TASKSPACE_KEYS.iter().map(|k| k.id).collect();
    assert_eq!(ours, ids, "every registered workspace key has a row, in the sets' order");
    let defs = photocraft_engine::keymap_defs::taskspace_defs();
    for theirs in &registered {
        let mine = defs.iter().find(|d| d.command == theirs.command).expect("a row");
        assert_eq!(mine.label, theirs.label, "{}", theirs.command.id);
        assert_eq!(mine.scope, theirs.scope, "{}", theirs.command.id);
        assert_eq!(mine.kind, theirs.kind, "{}", theirs.command.id);
        let shown = |d: &CommandDef| d.defaults.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(shown(mine), shown(theirs), "{}: default keys", theirs.command.id);
    }
}

/// Taskspaces lists the two workspaces, each with its tools and its other keys, and nothing else.
#[test]
fn taskspaces_lists_each_workspace_with_its_tools_and_properties() {
    let mut h = harness();
    open(&mut h);
    let session = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open");
    let listed: Vec<&CommandDef> = session.keymap.catalog().iter().filter(|row| category_of(row) == TASKSPACES_AREA).collect();
    assert_eq!(listed.len(), TASKSPACE_KEYS.len(), "every workspace key, and only those");
    for (workspace, tool, property) in
        [("Select and Mask", "Refine Edge Brush Tool", "Black & White"), ("Content-Aware Fill", "Sampling Brush Tool", "Hide Sampling Area")]
    {
        let path = |section: &str, name: &str| vec![workspace.to_owned(), section.to_owned(), name.to_owned()];
        assert!(listed.iter().any(|row| row.paths.first() == Some(&path(TOOLS_SECTION, tool))), "{workspace} > Tools > {tool}");
        assert!(listed.iter().any(|row| row.paths.first() == Some(&path(PROPERTIES_SECTION, property))), "{workspace} > Properties > {property}");
    }
    choose(&mut h, TASKSPACES_AREA);
    let shown = texts(&h);
    assert!(shown.iter().any(|t| t == "Select and Mask"), "the first workspace heads the list: {shown:?}");
    assert!(!shown.iter().any(|t| t.starts_with("Move Tool")), "the toolbar's tools stay under Tools");
    for (query, workspace, name) in [("Black", "Select and Mask", "Black & White"), ("Sampling", "Content-Aware Fill", "Hide Sampling Area")] {
        find(&mut h, query);
        let shown = texts(&h);
        assert!(shown.iter().any(|t| t == workspace) && shown.iter().any(|t| t.starts_with(name)), "{query} finds {workspace} > {name}: {shown:?}");
    }
}

/// A workspace key clashes only with the same workspace's keys: K in Select and Mask is Black & White's, and B there
/// is free although the toolbar's Brush has it.
#[test]
fn a_workspace_key_clashes_only_inside_its_workspace() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TASKSPACES_AREA);
    press(&mut h, "Hand Tool: H", Key::K);
    let shown = texts(&h);
    assert!(shown.iter().any(|t| t.contains("K is used by Black & White")), "Black & White holds K in Select and Mask: {shown:?}");
    assert!(!shown.iter().any(|t| t.contains("Frame Tool")), "the toolbar's K does not clash inside the workspace");
    accept(&mut h);
    assert_eq!(keys(h.state(), "selectMask.hand"), ["K"]);
    assert!(keys(h.state(), "maskView.black_and_white").is_empty(), "Black & White lost K");
    assert_eq!(keys(h.state(), "fill.hand"), ["H"], "the other workspace keeps its key");
    assert_eq!(keys(h.state(), "tools.select.hand"), ["H"], "the toolbar's Hand Tool keeps its key");
    find(&mut h, "Sampling Brush");
    press(&mut h, "Sampling Brush Tool: B", Key::G);
    assert!(!texts(&h).iter().any(|t| t.contains("is used by")), "the toolbar's G does not clash inside the workspace");
}

/// OK saves a workspace key, and a key taken away is saved as taken away; the runtime gets both under the
/// workspace's command id, which is the one the workspace answers to.
#[test]
fn a_key_given_in_a_workspace_is_saved_for_the_workspace() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TASKSPACES_AREA);
    press(&mut h, "Hand Tool: H", Key::K);
    accept(&mut h);
    let ctx = h.ctx.clone();
    super::shortcuts::press_ok(h.state_mut(), &ctx);
    h.run_steps(3);
    let prefs = h.state().session.prefs();
    assert_eq!(prefs.shortcuts.get("selectMask.hand").map(String::as_str), Some("K"));
    assert_eq!(prefs.shortcuts.get("maskView.black_and_white").map(String::as_str), Some(""), "the key taken away stays away");
    let overrides = photocraft_engine::keymap_defs::prefs_overrides(prefs);
    assert_eq!(overrides.get("selectMask.hand"), Some(&["K".to_owned()][..]));
    assert_eq!(overrides.get("maskView.black_and_white"), Some(&[][..]), "the runtime unbinds Black & White");
    assert!(overrides.get("fill.hand").is_none(), "the other workspace keeps its default");
}

/// The tick is offered for Tools and Taskspaces only, off at first, and is kept after Cancel.
#[test]
fn the_tick_shows_for_tools_and_taskspaces_and_is_kept_after_cancel() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, MENU_AREA);
    assert_eq!(tick(&mut h), None, "not for Application Menus");
    choose(&mut h, TOOL_AREA);
    assert_eq!(tick(&mut h), Some(false), "off at first");
    click_tick(&mut h);
    assert_eq!(tick(&mut h), Some(true));
    choose(&mut h, TASKSPACES_AREA);
    assert_eq!(tick(&mut h), Some(true), "Taskspaces shares the tick");
    assert!(super::shortcuts::cancel(h.state_mut()), "Cancel closes the dialog");
    h.run_steps(2);
    open(&mut h);
    assert_eq!(tick(&mut h), Some(true), "Cancel keeps the tick");
}

/// Ticked, a tool's key goes to the same tool in every workspace; the waiting key names the workspace key it takes,
/// and that key loses it.
#[test]
fn ticked_a_tool_key_goes_to_the_same_tool_in_every_workspace() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    click_tick(&mut h);
    find(&mut h, "Hand");
    press(&mut h, "Hand Tool: H", Key::K);
    let shown = texts(&h);
    assert!(
        shown.iter().any(|t| t.contains(IN_USE) && t.contains("- Taskspaces > Select and Mask > Black & White")),
        "the warning names the key it takes: {shown:?}"
    );
    accept(&mut h);
    assert_eq!(keys(h.state(), "tools.select.hand"), ["K"]);
    assert_eq!(keys(h.state(), "selectMask.hand"), ["K"], "Select and Mask's Hand Tool");
    assert_eq!(keys(h.state(), "fill.hand"), ["K"], "Content-Aware Fill's Hand Tool");
    assert!(keys(h.state(), "maskView.black_and_white").is_empty(), "Black & White lost K");
    assert_eq!(keys(h.state(), "selectMask.zoom"), ["Z"], "the other tools keep theirs");
}

/// Ticked, only the key the edit changes goes to the workspaces: a second key the toolbar's tool already had stays out
/// of them, so a workspace command holding it keeps it, as the waiting key's warning (which names nothing) said.
#[test]
fn ticked_only_the_changed_key_goes_to_the_workspaces() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    let second = craft::keymap::Binding::parse("K").expect("a key");
    super::shortcuts::assign(h.state_mut(), &CommandRef::new("tools.select.hand"), second, craft::keymap::Policy::Keep).expect("a second key");
    h.run_steps(2);
    click_tick(&mut h);
    find(&mut h, "Hand");
    press(&mut h, "Hand Tool: H", Key::G);
    assert!(!texts(&h).iter().any(|t| t.contains(IN_USE)), "G takes nothing in the workspaces");
    accept(&mut h);
    assert_eq!(keys(h.state(), "tools.select.hand"), ["G", "K"]);
    assert_eq!(keys(h.state(), "selectMask.hand"), ["G"], "H leaves the workspace's Hand Tool and G comes in; K stays out");
    assert_eq!(keys(h.state(), "maskView.black_and_white"), ["K"], "Black & White keeps K");
}

/// Unticked, a tool's key stays with the toolbar's tool, and the waiting key warns of nothing in the workspaces.
#[test]
fn unticked_a_tool_key_leaves_the_workspaces_alone() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    find(&mut h, "Hand");
    press(&mut h, "Hand Tool: H", Key::K);
    assert!(!texts(&h).iter().any(|t| t.contains(IN_USE)), "no workspace warning");
    accept(&mut h);
    assert_eq!(keys(h.state(), "tools.select.hand"), ["K"]);
    assert_eq!(keys(h.state(), "selectMask.hand"), ["H"]);
    assert_eq!(keys(h.state(), "maskView.black_and_white"), ["K"]);
}

/// Headless: `edit.keyboardShortcuts` lists and sets the workspace keys, takes a key only inside its workspace, and
/// with `applyToAll` gives a tool's key to the same tool in every workspace, naming what it took.
#[test]
fn headless_keyboard_shortcuts_sets_workspace_keys_and_applies_to_all() {
    let mut s = photocraft_engine::Session::new();
    let listed = s.execute("edit.keyboardShortcuts", json!({"list": true})).expect("the list");
    let commands = listed["commands"].as_array().expect("commands");
    let row = commands.iter().find(|c| c["id"] == "maskView.black_and_white").expect("Black & White is listed");
    assert_eq!(row["taskspace"], "Select and Mask");
    assert_eq!(row["shortcut"], "K");

    s.execute("edit.keyboardShortcuts", json!({"set": {"maskView.black_and_white": "H"}})).expect("a workspace key");
    let prefs = s.prefs();
    assert_eq!(prefs.shortcuts.get("selectMask.hand").map(String::as_str), Some(""), "Select and Mask's Hand Tool lost H");
    assert!(!prefs.shortcuts.contains_key("tools.select.hand"), "the toolbar's Hand Tool keeps H");
    assert!(!prefs.shortcuts.contains_key("fill.hand"), "the other workspace keeps H");

    let mut s = photocraft_engine::Session::new();
    let reply = s.execute("edit.keyboardShortcuts", json!({"set": {"tools.select.hand": "K"}, "applyToAll": true})).expect("apply to all");
    assert_eq!(reply["changedInUse"], json!(["Taskspaces > Select and Mask > Black & White"]));
    let prefs = s.prefs();
    for id in ["tools.select.hand", "selectMask.hand", "fill.hand"] {
        assert_eq!(prefs.shortcuts.get(id).map(String::as_str), Some("K"), "{id}");
    }
    assert_eq!(prefs.shortcuts.get("maskView.black_and_white").map(String::as_str), Some(""));

    // Only keys the call really takes are named: none without conflict removal, none from a command it gives keys itself.
    let mut s = photocraft_engine::Session::new();
    let reply = s
        .execute("edit.keyboardShortcuts", json!({"set": {"tools.select.hand": "K"}, "applyToAll": true, "removeConflicts": false}))
        .expect("without conflict removal");
    assert!(reply.get("changedInUse").is_none(), "nothing is taken: {reply}");
    assert!(!s.prefs().shortcuts.contains_key("maskView.black_and_white"), "Black & White keeps K");
    let mut s = photocraft_engine::Session::new();
    let reply = s
        .execute("edit.keyboardShortcuts", json!({"set": {"tools.select.hand": "K", "maskView.black_and_white": "Q"}, "applyToAll": true}))
        .expect("Black & White moves in the same call");
    assert!(reply.get("changedInUse").is_none(), "Black & White gets its own key: {reply}");
    assert_eq!(s.prefs().shortcuts.get("maskView.black_and_white").map(String::as_str), Some("Q"));

    // As in the dialog, only the change goes to the workspaces: a workspace Hand on Q keeps Q and gets G beside it,
    // and a key added as a further key goes along too, taken from the workspace command that held it.
    let mut s = photocraft_engine::Session::new();
    s.execute("edit.keyboardShortcuts", json!({"set": {"selectMask.hand": "Q"}})).expect("the workspace Hand on Q");
    s.execute("edit.keyboardShortcuts", json!({"set": {"tools.select.hand": "G"}, "applyToAll": true})).expect("G for the Hand Tool");
    let effective = |s: &photocraft_engine::Session, id: &str, default: &str| {
        let prefs = s.prefs();
        let main = prefs.shortcut(id, Some(default)).map(str::to_owned);
        let further = prefs.alternates(id, main.as_deref());
        (main, further)
    };
    assert_eq!(effective(&s, "selectMask.hand", "H"), (Some("Q".to_owned()), vec!["G".to_owned()]), "Q stays, G comes in");
    assert_eq!(effective(&s, "fill.hand", "H"), (Some("G".to_owned()), vec![]), "H leaves, G comes in");
    let reply = s.execute("edit.keyboardShortcuts", json!({"alternates": {"tools.select.hand": ["Y"]}, "applyToAll": true})).expect("a further key");
    assert_eq!(reply["changedInUse"], json!(["Taskspaces > Select and Mask > On Layers"]));
    assert_eq!(effective(&s, "selectMask.hand", "H"), (Some("Q".to_owned()), vec!["G".to_owned(), "Y".to_owned()]));
    assert_eq!(effective(&s, "maskView.on_layers", "Y"), (None, vec![]), "On Layers lost Y");

    let mut s = photocraft_engine::Session::new();
    let reply = s.execute("edit.keyboardShortcuts", json!({"set": {"tools.select.hand": "K"}})).expect("without the tick");
    assert!(reply.get("changedInUse").is_none());
    assert!(!s.prefs().shortcuts.contains_key("selectMask.hand"), "without applyToAll the workspaces keep their keys");
}

/// Headless `applyToAll` carries exactly the change the call makes to the toolbar tool's keys, read from the stored
/// keys after the call: a further key on a tool without a main key, a `null` reset, a workspace key the same call gives
/// another command, and a workspace key kept on purpose with `removeConflicts: false`.
#[test]
fn headless_apply_to_all_carries_only_the_change() {
    fn keys(s: &photocraft_engine::Session, id: &str, default: &str) -> (Option<String>, Vec<String>) {
        let prefs = s.prefs();
        let main = prefs.shortcut(id, Some(default)).map(str::to_owned);
        let further = prefs.alternates(id, main.as_deref());
        (main, further)
    }
    let run = |s: &mut photocraft_engine::Session, call: serde_json::Value| s.execute("edit.keyboardShortcuts", call).expect("the call");

    // A tool with no main key and K as a further key: clearing K takes it from the workspaces too.
    let mut s = photocraft_engine::Session::new();
    run(&mut s, json!({"set": {"tools.select.hand": ""}, "alternates": {"tools.select.hand": ["K"]}, "applyToAll": true}));
    assert_eq!(keys(&s, "selectMask.hand", "H"), (Some("K".to_owned()), vec![]));
    run(&mut s, json!({"alternates": {"tools.select.hand": []}, "applyToAll": true}));
    assert_eq!(keys(&s, "selectMask.hand", "H"), (None, vec![]), "K left the workspace Hand with the toolbar's");

    // A `null` reset of the further keys still carries the new main key.
    let mut s = photocraft_engine::Session::new();
    run(&mut s, json!({"set": {"tools.select.hand": "K"}, "alternates": {"tools.select.hand": null}, "applyToAll": true}));
    assert_eq!(keys(&s, "selectMask.hand", "H"), (Some("K".to_owned()), vec![]));
    assert_eq!(keys(&s, "fill.hand", "H"), (Some("K".to_owned()), vec![]));

    // The same call gives Black & White the workspace Hand's Q: Hand loses Q as it would without the tick, and gets G.
    let mut s = photocraft_engine::Session::new();
    run(&mut s, json!({"set": {"selectMask.hand": "Q"}}));
    run(&mut s, json!({"set": {"tools.select.hand": "G", "maskView.black_and_white": "Q"}, "applyToAll": true}));
    assert_eq!(keys(&s, "selectMask.hand", "H"), (Some("G".to_owned()), vec![]));
    assert_eq!(keys(&s, "maskView.black_and_white", "K"), (Some("Q".to_owned()), vec![]));

    // A workspace key shared on purpose stays shared: only G is new, so only G can take anything.
    let mut s = photocraft_engine::Session::new();
    run(&mut s, json!({"set": {"selectMask.hand": "K"}, "removeConflicts": false}));
    let reply = run(&mut s, json!({"set": {"tools.select.hand": "G"}, "applyToAll": true}));
    assert!(reply.get("changedInUse").is_none(), "nothing was taken: {reply}");
    assert_eq!(keys(&s, "selectMask.hand", "H"), (Some("K".to_owned()), vec!["G".to_owned()]));
    assert_eq!(keys(&s, "maskView.black_and_white", "K"), (Some("K".to_owned()), vec![]), "Black & White keeps K");

    // The propagated list keeps the limit on further keys: seven plus G fits, eight plus G is refused and stores nothing.
    let seven = ["A", "C", "D", "I", "N", "S", "U"];
    let mut s = photocraft_engine::Session::new();
    run(&mut s, json!({"set": {"selectMask.hand": "Q"}, "alternates": {"selectMask.hand": seven}, "removeConflicts": false}));
    run(&mut s, json!({"set": {"tools.select.hand": "G"}, "applyToAll": true}));
    assert_eq!(keys(&s, "selectMask.hand", "H").1.len(), 8, "seven further keys and G");
    let mut s = photocraft_engine::Session::new();
    let eight = ["A", "C", "D", "I", "N", "S", "U", "V"];
    run(&mut s, json!({"set": {"selectMask.hand": "Q"}, "alternates": {"selectMask.hand": eight}, "removeConflicts": false}));
    let refused = s.execute("edit.keyboardShortcuts", json!({"set": {"tools.select.hand": "G"}, "applyToAll": true}));
    assert!(refused.is_err(), "a ninth further key is refused");
    assert!(!s.prefs().shortcuts.contains_key("tools.select.hand"), "the refused call stored nothing");
    assert_eq!(keys(&s, "selectMask.hand", "H").1.len(), 8);
}

/// A workspace tool that already holds a main key and eight further ones is left as it was when Apply to All Commands
/// would give it another: the engine takes at most that many, and OK would otherwise be refused whole. The toolbar's
/// tool and the other workspace take the key, and OK saves.
#[test]
fn ticked_a_workspace_tool_at_its_key_limit_is_left_alone_and_ok_saves() {
    let mut h = harness();
    open(&mut h);
    // Nine keys that are not the toolbar tool's H, so the key the edit takes from the toolbar's tool is not one of them.
    let workspace_tool = CommandRef::new("selectMask.hand");
    let none = h.state_mut().prefs_rt.shortcuts.as_mut().expect("the dialog is open");
    none.keymap.set_bindings(&workspace_tool, vec![craft::keymap::Binding::parse("L").expect("a key")], craft::keymap::Policy::Steal).expect("replaces");
    for key in ["A", "C", "D", "E", "F", "G", "I", "J"] {
        let binding = craft::keymap::Binding::parse(key).expect("a key");
        super::shortcuts::assign(h.state_mut(), &workspace_tool, binding, craft::keymap::Policy::Steal).expect("assigns");
    }
    let before = keys(h.state(), "selectMask.hand");
    assert_eq!(before.len(), 9, "a main key and eight further ones: {before:?}");
    choose(&mut h, TOOL_AREA);
    click_tick(&mut h);
    find(&mut h, "Hand");
    press(&mut h, "Hand Tool: H", Key::K);
    accept(&mut h);
    assert_eq!(keys(h.state(), "tools.select.hand"), ["K"], "the toolbar's Hand Tool took the key");
    assert_eq!(keys(h.state(), "selectMask.hand"), before, "the full workspace tool is left as it was");
    assert_eq!(keys(h.state(), "fill.hand"), ["K"], "the other workspace took it");
    let ctx = h.ctx.clone();
    super::shortcuts::press_ok(h.state_mut(), &ctx);
    h.run_steps(3);
    assert_eq!(h.state().session.prefs().shortcuts.get("tools.select.hand").map(String::as_str), Some("K"), "OK saved the toolbar's key");
}
