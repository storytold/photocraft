//! The Info panel explains the Magic Wand while a document is open (#27207).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

/// Whether the hint is a line of the panel, and whether the live region announces it.
fn hint(h: &Harness<'_, Box<PhotocraftApp>>) -> (bool, bool) {
    let has = |live: bool| h.query_all_by_label(super::magic_wand_hint()).any(|node| (node.accesskit_node().role() == Role::Status) == live);
    (has(false), has(true))
}

#[test]
fn info_shows_and_announces_the_magic_wand_hint_only_for_that_tool_and_a_document() {
    let mut session = photocraft_engine::Session::new();
    session.edit_prefs(|prefs| {
        prefs.interface.language = "en".into();
        // Without the Home screen, the panels stay up when the last document closes.
        prefs.general.auto_show_home_screen = false;
    });
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    crate::tool_memory::select(&mut app, Tool::PolygonLasso);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let mut h = app_harness(app);
    assert_eq!(hint(&h), (false, false), "another tool");

    crate::tool_memory::select(h.state_mut(), Tool::MagicWand);
    h.run_steps(4);
    assert_eq!(hint(&h), (true, true), "shown and announced");
    let keys: &[&str] = if cfg!(target_os = "macos") { &["Shift", "Option", "Command"] } else { &["Shift", "Alt", "Ctrl"] };
    assert!(keys.iter().all(|key| super::magic_wand_hint().contains(key)));

    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(4);
    assert!(h.state().session.active().is_none());
    assert!(!hint(&h).0, "no document");
}
