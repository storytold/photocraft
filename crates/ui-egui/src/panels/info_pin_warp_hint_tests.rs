//! The hint line while a Pin Warp session is open: what a click does, how it ends and what Shift and Alt add (#31221).

use craft::ui::runtime::frame::take_output;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

const MOVE: &str = "Drag to move the layer or selection.";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 40, "y": 40, "width": 80, "height": 60})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.panels.context_task_bar = false;
    crate::tool_memory::select(&mut app, tool);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app_harness(app)
}

fn first_line() -> &'static str {
    super::pin_warp_hint()[0].unwrap()
}

fn second_line() -> &'static str {
    super::pin_warp_hint()[1].unwrap()
}

fn shows(h: &H, text: &str) -> bool {
    h.query_all_by_label(text).next().is_some()
}

fn has(h: &H, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Opens the session and returns what the live region announced while the panel caught up.
fn open(h: &mut H) -> Vec<String> {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.puppetWarp", json!({})).unwrap();
    let mut heard = Vec::new();
    for _ in 0..6 {
        h.run_steps(1);
        heard.extend(take_output(&h.ctx).announcements.iter().map(ToString::to_string));
    }
    assert!(h.state().distort.puppet.is_some(), "the session is open");
    heard
}

#[test]
fn the_hint_names_the_click_the_ending_and_the_modifier_keys() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (first, second) = (first_line(), second_line());
    assert!(first.contains("add a pin") && first.contains("select one"), "{first}");
    let (enter, alt) = if cfg!(target_os = "macos") { ("Return", "Option") } else { ("Enter", "Alt") };
    assert!(first.contains(enter) && first.contains("Escape"), "{first}");
    assert!(second.contains("Shift") && second.contains(alt), "{second}");
}

/// The session's hint replaces the active tool's, whichever tool that is, and the tool's returns when it ends.
#[test]
fn an_open_session_shows_its_hint_in_place_of_the_tools_and_commit_and_cancel_bring_it_back() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for tool in [Tool::Move, Tool::Brush] {
        for commit in [true, false] {
            let mut h = harness(tool);
            let tool_line = if tool == Tool::Move { MOVE } else { "Drag to paint with the foreground color." };
            assert!(has(&h, tool_line), "{tool:?}: the tool's hint first");
            let heard = open(&mut h);
            let expected = format!("{} {}", first_line(), second_line());
            assert_eq!(heard.iter().filter(|text| **text == expected).count(), 1, "{tool:?}: the session hint is announced once: {heard:?}");
            assert!(shows(&h, first_line()), "{tool:?}: session hint");
            assert!(shows(&h, second_line()), "{tool:?}: session options line");
            assert!(!has(&h, tool_line), "{tool:?}: tool hint gone");
            if commit {
                crate::puppet_ui::commit(h.state_mut());
            } else {
                h.state_mut().distort.puppet = None;
            }
            h.run_steps(6);
            assert!(h.state().distort.puppet.is_none(), "{tool:?} commit={commit}: the session ends");
            assert!(!shows(&h, first_line()), "{tool:?} commit={commit}: session hint gone");
            assert!(has(&h, tool_line), "{tool:?} commit={commit}: tool hint back");
        }
    }
}

/// A session left on a document that is no longer active has no hint, even before the cleanup that drops it runs.
#[test]
fn a_session_on_another_document_has_no_hint() {
    let mut h = harness(Tool::Brush);
    open(&mut h);
    assert!(super::pin_warp_open(h.state()), "open on the active document");
    let app = h.state_mut();
    app.session.execute("file.new", json!({"width": 60, "height": 40, "depth": 8})).unwrap();
    assert!(app.distort.puppet.is_some(), "the stale session is still there");
    assert!(!super::pin_warp_open(app), "it is not on the active document");
}

/// The panel's content version changes when the session opens and when it ends, with no pointer move or edit.
#[test]
fn the_panels_version_follows_the_session() {
    let mut h = harness(Tool::Brush);
    let closed = crate::panels::region_versions::panel(h.state(), "info");
    open(&mut h);
    let opened = crate::panels::region_versions::panel(h.state(), "info");
    assert_ne!(closed, opened, "opening the session");
    h.state_mut().distort.puppet = None;
    assert_ne!(crate::panels::region_versions::panel(h.state(), "info"), opened, "ending it");
}
