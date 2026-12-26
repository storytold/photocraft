//! The Info panel shows the idle Mixer Brush hint with a document open (#27180). Held modifiers (not measured on
//! the reference application), no document and other tools keep their previous lines.

use egui::accesskit::Role;
use egui::{Event, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

const HINT: &str = if cfg!(target_os = "macos") {
    "Drag to paint with the loaded colors. Shift, Option and Command change the brush options."
} else {
    "Drag to paint with the loaded colors. Shift, Alt and Ctrl change the brush options."
};

const BRUSH_HINT: &str = if cfg!(target_os = "macos") {
    "Drag to paint with the foreground color. Shift, Option and Command change the brush options."
} else {
    "Drag to paint with the foreground color. Shift, Alt and Ctrl change the brush options."
};

fn app_with(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    crate::tool_memory::select(&mut app, tool);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app
}

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn shown(h: &H, text: &str) -> bool {
    h.query_by_role_and_label(Role::Label, text).is_some()
}

#[test]
fn info_shows_the_mixer_brush_hint_when_idle_with_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app_with(Tool::MixerBrush));
    h.run_steps(4);
    assert!(shown(&h, HINT), "idle Mixer Brush");
}

#[test]
fn info_keeps_no_mixer_brush_line_while_a_modifier_is_held() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app_with(Tool::MixerBrush));
    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    for mods in [Modifiers::SHIFT, Modifiers::ALT, command] {
        h.event(Event::ModifiersChanged(mods));
        h.run_steps(4);
        assert!(!shown(&h, HINT), "held {mods:?}");
        assert!(!shown(&h, BRUSH_HINT), "held {mods:?}");
    }
}

#[test]
fn info_shows_no_mixer_brush_line_without_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app_with(Tool::MixerBrush));
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(4);
    assert!(h.state().session.active().is_none());
    assert!(!shown(&h, HINT), "no open document");
}

#[test]
fn info_leaves_other_tools_lines_unchanged() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app_with(Tool::Brush));
    h.run_steps(4);
    assert!(shown(&h, BRUSH_HINT), "Brush keeps its line");
    assert!(!shown(&h, HINT), "Brush does not show the Mixer Brush line");
    crate::tool_memory::select(h.state_mut(), Tool::Pencil);
    h.run_steps(4);
    assert!(!shown(&h, HINT) && !shown(&h, BRUSH_HINT), "Pencil has no line");
}
