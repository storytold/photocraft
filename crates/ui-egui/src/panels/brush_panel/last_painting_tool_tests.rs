//! #28240: a brush preset picked with a tool that has no brush goes to the painting tool used last.
//! `brush_preset_tool_switch_tests` has the cases without one and with a brush tool active.

use craft::keymap::Mods;
use craft::ui::patterns::presets::PresetEvent;
use photocraft_engine::paint::BrushPreset;
use serde_json::json;

use super::brushes::{BrushKey, apply_events};
use super::*;
use crate::state::Tool;

#[test]
fn a_preset_picked_with_the_move_tool_goes_to_the_last_painting_tool() {
    // The tool used before Move, whether it is hidden in Extra Tools, and the tool the pick ends on.
    for (last, hidden, expected) in [
        (Tool::CloneStamp, false, Tool::CloneStamp),
        // Not measured in the reference: these keep going to the Brush.
        (Tool::CloneStamp, true, Tool::Brush),
        (Tool::QuickSelection, false, Tool::Brush),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        *app.session.tools.presets = std::sync::Arc::new(vec![BrushPreset {
            name: "Plain".into(),
            brush: BrushSettings { size: 33.0, ..Default::default() },
            builtin: false,
            group: String::new(),
            folder: Vec::new(),
            captures: Default::default(),
        }]);
        for tool in [last, Tool::Move] {
            crate::tool_memory::select(&mut app, tool);
            crate::paint_mouse::sync_tool_brush(&mut app);
        }
        if hidden {
            app.session.edit_prefs(|prefs| prefs.toolbar.hidden.push(format!("{last:?}")));
        }
        let history = app.session.active().unwrap().history.past_len();
        let key = BrushKey::Preset("Plain".into());
        apply_events(&mut app, vec![PresetEvent::select(key.clone(), Mods::default())], &[key]);
        let case = format!("{last:?}, hidden: {hidden}");
        assert_eq!((app.ui.tool, app.ui.brush_tool), (expected, expected), "{case}");
        assert_eq!(app.session.tools.brush.size, 33.0, "{case}: the preset's tip");
        assert_eq!(app.session.active().unwrap().history.past_len(), history, "{case}: no History state");
    }
}
