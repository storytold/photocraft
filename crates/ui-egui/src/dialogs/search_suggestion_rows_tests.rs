//! Edit › Search lists up to four matches: an icon, the label and the innermost menu's name, with "Open" or "Select" on
//! the highlighted row (#26536).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::PhotocraftApp;

/// The name and the action word of each row `query` lists.
fn rows(query: &str) -> Vec<(String, Option<String>)> {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
        // The best match leads the list and "see all results" ends it (#26540).
        session.edit_prefs(|prefs| prefs.search.quick_select = true);
        session.execute("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    h.run_steps(6);
    h.state_mut().ui.palette.open = true;
    h.run_steps(4);
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(egui::Event::Text(query.into()));
    h.run_steps(4);
    h.query_all_by_role(Role::ListBoxOption).map(|row| (row.accesskit_node().label().unwrap_or_default(), row.accesskit_node().description())).collect()
}

#[test]
fn a_query_lists_up_to_four_commands_and_tools_and_the_first_says_what_enter_does() {
    let levels = [
        ("Levels… Adjustments".to_owned(), Some("Open".to_owned())),
        ("Levels… New Adjustment Layer".to_owned(), None),
        ("levels - see all results".to_owned(), None),
    ];
    assert_eq!(rows("levels"), levels);

    let blur = rows("blur");
    assert_eq!(blur.len(), super::SUGGESTIONS + 1, "{blur:?}");
    assert!(blur.iter().any(|(name, _)| name == "Blur Tool"), "a tool names no menu: {blur:?}");
}

/// #31826: the menus name the step Edit › Undo takes back, but Edit › Search keeps the plain command name, so a search
/// for "undo" lists Edit › Undo before Edit › Purge › Undo. The name of each row `query` lists, after a Ripple that Edit › Undo would name in the menus.
fn rows_after_ripple(query: &str) -> Vec<String> {
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
        session.edit_prefs(|prefs| prefs.search.quick_select = true);
        session.execute("file.new", serde_json::json!({"width": 32, "height": 32, "background": "white"})).unwrap();
        session.execute("layer.new.layer", serde_json::json!({})).unwrap();
        session.execute("edit.fill", serde_json::json!({"contents": "black"})).unwrap();
        session.execute("filter.distort.ripple", serde_json::json!({})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    h.run_steps(6);
    h.state_mut().ui.palette.open = true;
    h.run_steps(4);
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(egui::Event::Text(query.into()));
    h.run_steps(4);
    h.query_all_by_role(Role::ListBoxOption).map(|row| row.accesskit_node().label().unwrap_or_default()).collect()
}

#[test]
fn undo_is_listed_plain_and_ahead_of_purge_undo() {
    let rows = rows_after_ripple("undo");
    assert_eq!(rows.first().map(String::as_str), Some("Undo Edit"), "{rows:?}");
    assert!(rows.iter().all(|row| !row.contains("Ripple")), "the search names no step: {rows:?}");
}

#[test]
fn the_entries_keep_plain_undo_and_redo_with_their_path() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", serde_json::json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app.run("layer.new.layer", serde_json::json!({})).unwrap();
    app.run("edit.fill", serde_json::json!({"contents": "black"})).unwrap();
    app.run("filter.distort.ripple", serde_json::json!({})).unwrap();
    app.run("edit.undo", serde_json::json!({})).unwrap();
    let ctx = app.ctx().clone();
    let listed = super::entries(&mut app, &ctx);
    let entry = |id: &str| listed.iter().find(|entry| entry.command().id == id).unwrap();
    for (id, name) in [("edit.undo", "Undo"), ("edit.redo", "Redo")] {
        let entry = entry(id);
        assert_eq!(entry.label().as_str(), name);
        assert_eq!(entry.path().iter().map(|part| part.as_str()).collect::<Vec<_>>(), ["Edit"]);
    }
}
