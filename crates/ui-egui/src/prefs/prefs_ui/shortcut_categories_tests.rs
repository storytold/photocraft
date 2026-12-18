//! Edit › Keyboard Shortcuts: the Shortcuts For category dropdown. The dropdown names the
//! category whose shortcuts the dialog lists, opens on Application Menus, keeps the choice when the
//! dialog is closed with Cancel and opened again, and re-scopes the rows as the category changes.
//! The dialog itself, its search and its key recording are craft-menu's; these tests drive the
//! session the app wraps around it.

use craft::keymap::{Binding, CommandRef, Policy};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable as _, by};
use serde_json::json;

use super::shortcut_capture_tests::harness;
use super::shortcuts::{MENU_AREA, PANEL_AREA, TASKSPACES_AREA, TOOL_AREA, category_of, rebind, search, set_area, shortcuts_for};
use crate::PhotocraftApp;

fn label(n: &egui_kittest::Node<'_>) -> String {
    n.accesskit_node().label().map(|l| l.to_string()).unwrap_or_default()
}

/// Opens the dialog and lets it settle.
fn open(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    h.run_steps(5);
}

/// The category the open dialog lists.
fn area(app: &PhotocraftApp) -> String {
    let session = app.prefs_rt.shortcuts.as_ref().expect("the dialog is open");
    session.state.snapshot(&session.keymap).expect("a snapshot").area
}

/// The command names the table shows, top to bottom.
fn rows(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.run_steps(2);
    h.query_all(by().role(Role::Row)).map(|n| label(&n)).collect()
}

/// Picks the category `key` in the open dialog, as the dropdown does.
fn choose(h: &mut Harness<'_, Box<PhotocraftApp>>, key: &str) {
    let ctx = h.ctx.clone();
    set_area(h.state_mut(), &ctx, key).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

/// The Shortcuts For dropdown's entries, in the order it lists them.
fn dropdown(h: &mut Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    if let Some(node) = h.query_all_by_role(Role::ComboBox).find(|n| label(n).starts_with("Shortcuts For")) {
        node.click();
    } else {
        panic!("the dialog shows the Shortcuts For dropdown");
    }
    h.run_steps(3);
    h.query_all(by().role(Role::ListBoxOption)).map(|n| label(&n)).collect()
}

/// The categories in the order the dialog lists them, and the dropdown's own AccessKit value reads
/// the category in use. Panel Menus and Taskspaces have no rows yet (#25169 and #25170), and
/// stay in the dropdown all the same, so it does not change shape as they arrive.
#[test]
fn the_shortcuts_for_dropdown_lists_the_categories_in_order() {
    let mut h = harness();
    open(&mut h);
    let combo = h.query_all_by_role(Role::ComboBox).find(|n| label(n).starts_with("Shortcuts For")).expect("the Shortcuts For dropdown");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Application Menus"), "the combo box names the category in use");
    assert_eq!(dropdown(&mut h), ["Application Menus", "Panel Menus", "Tools", "Taskspaces"]);
    choose(&mut h, TOOL_AREA);
    let combo = h.query_all_by_role(Role::ComboBox).find(|n| label(n).starts_with("Shortcuts For")).expect("the Shortcuts For dropdown");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Tools"), "the combo box follows the choice");
    assert_eq!(shortcuts_for().iter().map(|area| area.label).collect::<Vec<_>>(), ["Application Menus", "Panel Menus", "Tools", "Taskspaces"]);
}

/// The dialog opens on Application Menus: the menu commands are listed, the tool rows are not.
#[test]
fn the_dialog_opens_on_application_menus() {
    let mut h = harness();
    open(&mut h);
    assert_eq!(area(h.state()), MENU_AREA);
    // The menus open closed (#25167): File shows its commands once opened.
    h.query_all(by().role(Role::Heading)).find(|n| label(n) == "File").expect("the File menu row").click();
    h.run_steps(3);
    let shown = rows(&mut h);
    assert!(shown.iter().any(|row| row == "Close"), "the menu commands are listed: {shown:?}");
    assert!(!shown.iter().any(|row| row.starts_with("Move Tool")), "the tool rows wait for their own category: {shown:?}");
    assert!(!shown.iter().any(|row| row.starts_with("Next ")), "a group's next tool is a tool key, not a menu command: {shown:?}");
}

/// Switching the category re-scopes the rows: Tools lists the tool rows and leaves the menu commands
/// out, and switching back lists the menu commands again.
#[test]
fn switching_the_category_lists_only_that_category() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    assert_eq!(area(h.state()), TOOL_AREA);
    let tools = rows(&mut h);
    assert!(tools.iter().any(|row| row.starts_with("Move Tool")), "the tool rows are listed: {tools:?}");
    assert!(!tools.iter().any(|row| row.starts_with("Copy")), "the menu commands are out: {tools:?}");

    choose(&mut h, MENU_AREA);
    assert_eq!(area(h.state()), MENU_AREA);
}

/// A tool group's "next tool" key is a tool key: it waits in the Tools category and is out of
/// Application Menus. The search reaches the row, which sits past the table's first screen.
#[test]
fn a_groups_next_tool_key_sits_in_the_tools_category() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, MENU_AREA);
    let ctx = h.ctx.clone();
    search(h.state_mut(), &ctx, "next move").unwrap_or_else(|e| panic!("the search field: {e}"));
    let menus = rows(&mut h);
    assert!(!menus.iter().any(|row| row.starts_with("Next Move Tool")), "no tool key in Application Menus: {menus:?}");
    choose(&mut h, TOOL_AREA);
    let tools = rows(&mut h);
    assert!(tools.iter().any(|row| row.starts_with("Next Move Tool")), "the tool category holds it: {tools:?}");
}

/// Every row the dialog's keymap holds is listed by exactly one Shortcuts For category, so the four
/// categories cannot quietly drop a command or list it twice: the menu rows, a recorded action, a
/// command with no menu row of its own, and the tool keys are all reachable. The predicates are the
/// ones the dialog's own entries carry.
#[test]
fn every_row_of_the_catalog_has_exactly_one_category() {
    let mut h = harness();
    // A recorded action: its row names no menu of its own.
    h.state_mut().run("actions.record", json!({"name": "Trial"})).unwrap();
    h.run_steps(2);
    open(&mut h);
    let rows = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap.catalog().to_vec();
    let areas = shortcuts_for();
    let listed_by = |row: &craft::keymap::CommandDef| areas.iter().filter(|area| (area.rows)(row)).count();
    let unlisted: Vec<&str> = rows.iter().filter(|row| listed_by(row) == 0).map(|row| row.command.id.as_str()).collect();
    assert!(unlisted.is_empty(), "every row shows in one of the four categories: {unlisted:?}");
    let twice: Vec<&str> = rows.iter().filter(|row| listed_by(row) > 1).map(|row| row.command.id.as_str()).collect();
    assert!(twice.is_empty(), "no row shows in two categories: {twice:?}");
    // Where the rows that name no menu land: an action row and a command the menu catalog does not know.
    let action = rows.iter().find(|row| row.command.id == "actions.play:Trial").expect("the recorded action is a row");
    assert_eq!(category_of(action), MENU_AREA, "an action keeps one place");
    let no_menu = rows.iter().find(|row| row.command.id == "prefs.get").expect("prefs.get is a row");
    assert!(no_menu.paths.is_empty(), "prefs.get names no menu: {:?}", no_menu.paths);
    assert_eq!(category_of(no_menu), MENU_AREA, "a row with no menu row is still reachable");
    // A tool stays with the tools.
    let pencil = rows.iter().find(|row| row.command.id == "tools.select.pencil").expect("the Pencil row");
    assert_eq!(category_of(pencil), TOOL_AREA);
}

/// A panel toggle and a workspace-opening command stay under Application Menus, where their menus
/// list them. Panel Menus holds the panels' own flyout commands and Taskspaces the keys used inside
/// a workspace; PhotoCraft has neither yet, so only the tool rail leaves Application Menus.
#[test]
fn panel_toggles_and_workspace_openers_stay_under_application_menus() {
    let mut h = harness();
    open(&mut h);
    let rows = h.state().prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap.catalog().to_vec();
    let of = |id: &str| category_of(rows.iter().find(|row| row.command.id == id).unwrap_or_else(|| panic!("{id} is a row")));
    assert_eq!(of("window.panel.actions"), MENU_AREA, "Window > Actions keeps its menu place");
    assert_eq!(of("type.panels.character"), MENU_AREA, "Type > Panels > Character Panel keeps its menu place");
    assert_eq!(of("select.selectAndMask"), MENU_AREA, "Select > Select and Mask… keeps its menu place");
    assert_eq!(of("edit.contentAwareFill"), MENU_AREA, "Edit > Content-Aware Fill… keeps its menu place");
    // Only the tool rail leaves Application Menus for now.
    assert_eq!(of("tools.select.pencil"), TOOL_AREA);
    let areas = shortcuts_for();
    let holds = |id: &str, command: &str| {
        let row = rows.iter().find(|row| row.command.id == command).expect(command);
        areas.iter().find(|area| area.id == id).is_some_and(|area| (area.rows)(row))
    };
    assert!(!holds(PANEL_AREA, "window.panel.actions"), "Panel Menus waits for the flyout rows (#25169)");
    assert!(!holds(TASKSPACES_AREA, "select.selectAndMask"), "Taskspaces waits for the keys used inside a workspace");
}

/// The category the dialog last showed is the one it opens on, including after Cancel.
#[test]
fn the_chosen_category_is_kept_across_openings_including_after_cancel() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    assert!(super::shortcuts::cancel(h.state_mut()), "Cancel closes the dialog");
    h.run_steps(2);
    open(&mut h);
    assert_eq!(area(h.state()), TOOL_AREA, "Cancel drops the key edits, not the category");
    let shown = rows(&mut h);
    assert!(shown.iter().any(|row| row.starts_with("Move Tool")), "the reopened dialog lists the tools: {shown:?}");
}

/// Neighbour guard: the search field still filters, inside the category in use.
#[test]
fn the_search_field_still_filters_within_the_chosen_category() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    let ctx = h.ctx.clone();
    search(h.state_mut(), &ctx, "lasso").unwrap_or_else(|e| panic!("the search field: {e}"));
    let shown = rows(&mut h);
    assert!(!shown.is_empty(), "lasso matches the lasso tools");
    assert!(shown.iter().all(|row| row.contains("Lasso")), "the search keeps the category's rows only: {shown:?}");
    assert!(!shown.iter().any(|row| row.starts_with("Move Tool")), "the search cut the other tools: {shown:?}");
}

/// Neighbour guard: a key recorded while a category is shown still lands on that command, and the
/// category in use is the one the next opening comes back to.
#[test]
fn a_key_assigned_in_the_tools_category_lands_on_that_command() {
    let mut h = harness();
    open(&mut h);
    choose(&mut h, TOOL_AREA);
    rebind(h.state_mut(), &CommandRef::new("tools.select.pencil"), Binding::parse("F8").unwrap(), Policy::Steal).unwrap();
    let ctx = h.ctx.clone();
    super::shortcuts::press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
    assert_eq!(h.state().session.prefs().shortcuts.get("tools.select.pencil").map(String::as_str), Some("F8"), "the key reached the tool");
    open(&mut h);
    assert_eq!(area(h.state()), TOOL_AREA, "the category stays after OK");
}

/// The command column's header and the search field's placeholder name the category in use, and
/// change with it: "Application Menu Command" and "Search in Application Menus" on opening, "Tool
/// Panel Command" and "Search in Tools" once Tools is chosen.
#[test]
fn the_column_header_and_search_placeholder_follow_the_category() {
    let mut h = harness();
    open(&mut h);
    let headers = |h: &mut Harness<'_, Box<PhotocraftApp>>| -> Vec<String> {
        h.run_steps(2);
        h.query_all_by_role(Role::ColumnHeader).map(|n| label(&n)).collect()
    };
    let placeholders = |h: &mut Harness<'_, Box<PhotocraftApp>>| -> Vec<String> {
        h.query_all(by().role(Role::SearchInput))
            .chain(h.query_all(by().role(Role::TextInput)))
            .filter_map(|n| n.accesskit_node().placeholder().map(str::to_owned))
            .collect()
    };
    let shown = headers(&mut h);
    assert!(shown.iter().any(|c| c == "Application Menu Command"), "the menu category names the column: {shown:?}");
    assert!(!shown.iter().any(|c| c == "Command"), "in place of the framework's word: {shown:?}");
    assert!(placeholders(&mut h).iter().any(|p| p == "Search in Application Menus"), "the search says where it looks");

    choose(&mut h, TOOL_AREA);
    let shown = headers(&mut h);
    assert!(shown.iter().any(|c| c == "Tool Panel Command"), "the column follows the category: {shown:?}");
    assert!(!shown.iter().any(|c| c == "Application Menu Command"), "the old header is gone: {shown:?}");
    let hints = placeholders(&mut h);
    assert!(hints.iter().any(|p| p == "Search in Tools"), "and so does the search: {hints:?}");
    assert!(!hints.iter().any(|p| p == "Search in Application Menus"), "the old placeholder is gone: {hints:?}");
}
