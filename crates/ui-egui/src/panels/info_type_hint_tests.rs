//! The Info panel's hint line for the Type tool, idle and while a type layer is edited (#17908).
//! The other Type-family tools are not measured in the reference application and keep today's
//! behaviour: no hint line at all.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

/// What the spacebar does, said the same way in both states.
const SPACEBAR: &str = "The spacebar switches to the navigation tools.";
/// How an open text edit ends; only shown while a type layer is being edited.
#[cfg(not(target_os = "macos"))]
const EDITING: &str = "Click outside the text, or press Escape, to accept it; Ctrl and period discard the edit.";
#[cfg(target_os = "macos")]
const EDITING: &str = "Click outside the text, or press Escape, to accept it; Command and period discard the edit.";
/// Hints of neighbouring tools, pinned so this change cannot move them.
#[cfg(not(target_os = "macos"))]
const BRUSH: &str = "Drag to paint with the foreground color. Shift, Alt and Ctrl change the brush options.";
#[cfg(target_os = "macos")]
const BRUSH: &str = "Drag to paint with the foreground color. Shift, Option and Command change the brush options.";
const GRADIENT: &str = "Drag to fill with a gradient.";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The Info panel open, a document with one horizontal type layer in it, and `tool` selected.
fn info_harness(tool: Tool) -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("type.create", json!({"text": "Hello", "x": 50.0, "y": 80.0, "size": 24.0})).unwrap();
    crate::tool_memory::select(&mut app, tool);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app.sync_views();
    app_harness(app)
}

/// A second harness pass so the panel has repainted after a state change.
fn settle(h: &mut AppHarness) {
    h.run_steps(4);
}

fn shown(h: &AppHarness, text: &str) -> bool {
    h.query_by_role_and_label(Role::Label, text).is_some()
}

/// Start editing the active type layer, as its Layers thumbnail does.
fn start_editing(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    settle(h);
}

#[test]
fn the_type_tool_shows_the_spacebar_hint_while_it_is_idle() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::Type);
    settle(&mut h);
    assert!(shown(&h, SPACEBAR), "Type tool, not editing");
    assert!(!shown(&h, EDITING), "nothing about committing while no edit is open");
}

#[test]
fn editing_a_type_layer_shows_how_the_edit_ends() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::Type);
    start_editing(&mut h);
    assert!(h.state().ui.text_edit.is_some(), "the edit session is open");
    assert!(shown(&h, EDITING), "the edit-mode hint");
    assert!(shown(&h, SPACEBAR), "the spacebar line stays while editing");
    let edit_line = h.get_by_role_and_label(Role::Label, EDITING).rect();
    let space_line = h.get_by_role_and_label(Role::Label, SPACEBAR).rect();
    assert!(edit_line.top() < space_line.top(), "how to end the edit reads above the spacebar line");

    crate::type_tool::cancel(h.state_mut());
    settle(&mut h);
    assert!(h.state().ui.text_edit.is_none(), "the edit ended");
    assert!(shown(&h, SPACEBAR), "back to the idle hint");
    assert!(!shown(&h, EDITING));
}

/// Not measured in the reference application: the Vertical Type tool, idle and editing, keeps
/// today's behaviour of no hint line.
#[test]
fn the_vertical_type_tool_still_shows_no_hint() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::VerticalType);
    settle(&mut h);
    assert!(!shown(&h, SPACEBAR), "Vertical Type, not editing");
    assert!(!shown(&h, EDITING));

    let made = h.state_mut().run("type.create", json!({"text": "Hello", "x": 50.0, "y": 80.0, "size": 24.0, "orientation": "vertical"})).unwrap();
    let id = made["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": id})).unwrap();
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    settle(&mut h);
    assert_eq!(h.state().ui.tool, Tool::VerticalType, "editing vertical text keeps the Vertical Type tool");
    assert!(h.state().ui.text_edit.is_some(), "the edit session is open");
    assert!(!shown(&h, SPACEBAR), "Vertical Type, editing");
    assert!(!shown(&h, EDITING));
}

/// Neighbour: another tool's hint line stays exactly as it is, and switching to it drops the
/// Type tool's lines.
#[test]
fn other_tools_keep_their_own_hint_lines() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::Type);
    settle(&mut h);
    assert!(shown(&h, SPACEBAR));

    crate::tool_memory::select(h.state_mut(), Tool::Brush);
    settle(&mut h);
    assert!(shown(&h, BRUSH), "the Brush hint is unchanged");
    assert!(!shown(&h, SPACEBAR));
    assert!(!shown(&h, EDITING));

    crate::tool_memory::select(h.state_mut(), Tool::Gradient);
    settle(&mut h);
    assert!(shown(&h, GRADIENT), "the Gradient hint is unchanged");
    assert!(!shown(&h, SPACEBAR));

    crate::tool_memory::select(h.state_mut(), Tool::Type);
    settle(&mut h);
    assert!(shown(&h, SPACEBAR), "the Type hint comes back");
    assert!(!shown(&h, BRUSH));
}

/// The hint needs an open document, like every other tool's hint line.
#[test]
fn the_type_hint_is_there_only_with_an_open_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::Type);
    settle(&mut h);
    assert!(shown(&h, SPACEBAR));
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    settle(&mut h);
    assert!(h.state().session.active().is_none());
    assert!(!shown(&h, SPACEBAR), "no document, no hint line");
    assert!(!shown(&h, EDITING));
}
