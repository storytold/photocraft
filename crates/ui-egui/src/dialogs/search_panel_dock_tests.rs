//! Edit › Search is a side panel docked at the end edge that leaves the app in use (#26535).

use egui::accesskit::Role;
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const WINDOW: egui::Vec2 = egui::vec2(1280.0, 800.0);

fn app(doc: bool) -> App {
    let mut h = Harness::builder().with_size(WINDOW).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
        if doc {
            session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
        }
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    h.run_steps(6);
    h
}

fn search(h: &mut App) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.search", json!({})).unwrap();
    h.run_steps(6);
}

/// Where the front Layers panel ends.
fn layers_right(h: &App) -> f32 {
    h.get_by_role_and_label(Role::TabPanel, "Layers").rect().right()
}

#[test]
fn the_panel_docks_beside_the_panels_and_leaves_the_keys_to_the_app_until_its_field_is_clicked() {
    let mut h = app(true);
    let (dock, history) = (layers_right(&h), h.state().session.active().unwrap().history.past_len());
    search(&mut h);
    let panel = h.get_by_role_and_label(Role::Group, "Search").rect();
    assert!((panel.right() - WINDOW.x).abs() < 1.0, "at the window's right edge: {panel:?}");
    assert!(layers_right(&h) < dock && layers_right(&h) <= panel.left() + 0.5, "the panel dock moved left of {panel:?}");
    assert!(h.query_all_by_role(Role::ListBoxOption).next().is_none(), "the start view lists nothing");

    assert!(!h.get_by_label("Search commands").is_focused());
    let colours = |h: &App| (h.state().session.tools.foreground, h.state().session.tools.background);
    let (foreground, background) = colours(&h);
    assert_ne!(foreground, background);
    h.key_press(Key::X);
    h.run_steps(4);
    assert_eq!(colours(&h), (background, foreground), "X still swaps the colours");

    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(Event::Text("lev".into()));
    h.run_steps(6);
    assert!(h.query_all_by_role(Role::ListBoxOption).any(|n| n.accesskit_node().label().is_some_and(|s| s.starts_with("Levels"))));
    // The first Escape hides the results, the second clears the field (#26539).
    for _ in 0..2 {
        h.key_press(Key::Escape);
        h.run_steps(4);
    }
    assert_eq!(h.get_by_label("Search commands").value().as_deref(), Some(""));
    assert!(h.state().ui.palette.open, "Escape leaves the panel open");
    h.get_by_label("Close Search").click();
    h.run_steps(4);
    assert!(!h.state().ui.palette.open);
    assert_eq!(layers_right(&h), dock, "the dock took its room back");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}

#[test]
fn search_on_home_leaves_home_for_the_workspace_and_shows_the_panel() {
    let mut h = app(false);
    assert!(h.state_mut().home_screen_up());
    search(&mut h);
    assert!(!h.state_mut().home_screen_up());
    assert!(h.query_by_role_and_label(Role::Group, "Search").is_some());
}
