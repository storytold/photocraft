//! The Info panel shows the idle Brush hint (#17731). That no tool has a hint without a document is tested with the
//! Magic Wand.

use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Event, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

const HINT: &str = if cfg!(target_os = "macos") {
    "Drag to paint with the foreground color. Shift, Option and Command change the brush options."
} else {
    "Drag to paint with the foreground color. Shift, Alt and Ctrl change the brush options."
};

#[test]
fn info_shows_the_brush_hint_only_without_modifiers() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let mut h = app_harness(app);
    assert!(h.query_by_role_and_label(Role::Label, HINT).is_some(), "idle Brush");

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    for mods in [Modifiers::SHIFT, command] {
        h.event(Event::ModifiersChanged(mods));
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Label, HINT).is_none(), "held {mods:?}");
    }

    h.event(Event::ModifiersChanged(Modifiers::NONE));
    let mut announcements = 0;
    for _ in 0..4 {
        h.run_steps(1);
        announcements += take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == HINT).count();
    }
    assert!(h.query_by_role_and_label(Role::Label, HINT).is_some());
    assert_eq!(announcements, 1);
}
