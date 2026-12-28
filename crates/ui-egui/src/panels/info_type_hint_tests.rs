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
type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A document with one horizontal type layer in it, the Info panel open, and `tool` selected.
fn info_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("type.create", json!({"text": "Hello", "x": 50.0, "y": 80.0, "size": 24.0})).unwrap();
    crate::tool_memory::select(&mut app, tool);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app
}

/// The Info panel open, a document with one horizontal type layer in it, and `tool` selected.
fn info_harness(tool: Tool) -> AppHarness {
    info_harness_of(info_app(tool))
}

/// A harness for an app that is already set up (a preference the stock app does not carry).
fn info_harness_of(mut app: Box<PhotocraftApp>) -> AppHarness {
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
fn editing_a_type_layer_shows_how_the_edit_ends() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::Type);
    assert!(shown(&h, SPACEBAR), "Type tool, not editing");
    assert!(!shown(&h, EDITING), "nothing about committing while no edit is open");
    start_editing(&mut h);
    assert!(h.state().ui.text_edit.is_some(), "the edit session is open");
    assert!(shown(&h, EDITING), "the edit-mode hint");
    assert!(shown(&h, SPACEBAR), "the spacebar line stays while editing");
    // A floating Info panel tall enough for both lines: a node out of the panel's view reports only the part that shows.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "info", "x": 400, "y": 120, "width": 320, "height": 520})).unwrap();
    settle(&mut h);
    let edit_line = h.get_by_role_and_label(Role::Label, EDITING).rect();
    let space_line = h.get_by_role_and_label(Role::Label, SPACEBAR).rect();
    assert!(edit_line.top() < space_line.top(), "how to end the edit reads above the spacebar line");

    crate::type_tool::cancel(h.state_mut());
    settle(&mut h);
    assert!(h.state().ui.text_edit.is_none(), "the edit ended");
    assert!(shown(&h, SPACEBAR), "back to the idle hint");
    assert!(!shown(&h, EDITING));
}

/// How an open text edit ends when Preferences > Type > "Use Escape to Commit" is off: Escape
/// throws the edit away, so it belongs with the discard keys and not with the accept gesture.
#[cfg(not(target_os = "macos"))]
const ESC_CAPS_OFF: &str = "Click outside the text to accept it; Escape, or Ctrl and period, discard the edit.";
#[cfg(target_os = "macos")]
const ESC_CAPS_OFF: &str = "Click outside the text to accept it; Escape, or Command and period, discard the edit.";

/// The hint follows the preference (on is the default): Escape accepts only while "Use Escape to Commit" is on, which
/// is what the editor itself does (`type_tool::controls`, and #12070 for the layers it keeps).
#[test]
fn the_edit_hint_follows_the_use_escape_to_commit_preference() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut off = info_app(Tool::Type);
    off.run("prefs.set", json!({"path": "type.useEscToCommit", "value": false})).unwrap();
    let mut off = info_harness_of(off);
    start_editing(&mut off);
    assert!(off.state().ui.text_edit.is_some(), "the edit session is open");
    assert!(!shown(&off, EDITING), "Escape does not accept while the preference is off");
    assert!(shown(&off, ESC_CAPS_OFF), "the hint names Escape with the discard keys");
    assert!(shown(&off, SPACEBAR), "the spacebar line stays");
}

/// Not measured in the reference application: the Type Mask tools and the Vertical Type tool, idle
/// and editing, keep today's behaviour of no hint line.
#[test]
fn the_other_type_tools_still_show_no_hint() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness(Tool::HorizontalTypeMask);
    for tool in [Tool::HorizontalTypeMask, Tool::VerticalTypeMask, Tool::VerticalType] {
        crate::tool_memory::select(h.state_mut(), tool);
        settle(&mut h);
        assert!(!shown(&h, SPACEBAR), "{tool:?}, not editing");
        assert!(!shown(&h, EDITING));
    }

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
