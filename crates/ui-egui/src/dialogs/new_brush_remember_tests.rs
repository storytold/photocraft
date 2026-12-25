//! #28234: the New Brush dialog opens with the checkboxes of the last OK, with any tool and after a restart.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::json;

use super::brush_preset_dialog;
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set};
use crate::state::Tool;

type App = Harness<'static, Box<PhotocraftApp>>;
type Boxes = [Option<bool>; 3];

fn harness(session: photocraft_engine::Session) -> App {
    Harness::builder().with_size(egui::vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default())
    })
}

/// Opens the dialog with `tool`, sets the boxes given and clicks `button`. Returns the boxes it opened with (`None`: not
/// offered) and the name it suggested.
fn visit(h: &mut App, tool: Tool, change: &[(&str, bool)], button: &str) -> (Boxes, String) {
    h.state_mut().ui.tool = tool;
    let id = brush_preset_dialog::open(h.state_mut(), None);
    h.run_steps(4);
    let opened = fields(h.state(), id);
    let boxes = ["captureSize", "toolSettings", "color"].map(|key| opened.bool(key));
    let name = opened.text("name").unwrap_or_default().to_owned();
    for (key, on) in change {
        set(h.state_mut(), id, key, json!(on)).unwrap();
    }
    h.run_steps(2);
    h.get_by_label(button).click();
    h.run_steps(4);
    (boxes, name)
}

#[test]
fn the_boxes_open_as_the_last_ok_left_them() {
    let mut h = harness(photocraft_engine::Session::new());
    let (fresh, first_name) = visit(&mut h, Tool::Brush, &[("captureSize", true), ("color", true)], "Cancel");
    assert_eq!(fresh, [Some(false), Some(true), Some(false)], "a fresh profile");
    // Include Color is ticked before its parent goes off: hidden, it is still kept.
    let (after_cancel, _) = visit(&mut h, Tool::Brush, &[("captureSize", true), ("color", true), ("toolSettings", false)], "OK");
    assert_eq!(after_cancel, fresh, "Cancel keeps nothing");
    // The Eraser has no Include Color: its OK leaves the Brush's alone.
    let (eraser, name) = visit(&mut h, Tool::Eraser, &[("toolSettings", true)], "OK");
    assert_eq!(eraser, [Some(true), Some(false), None], "the states of the OK, with another tool");
    assert_ne!(name, first_name, "the name is suggested anew");

    let saved = h.state().session.prefs_value().to_string();
    let mut restarted = photocraft_engine::Session::new();
    restarted.load_prefs_json(&saved).unwrap();
    let (relaunched, _) = visit(&mut harness(restarted), Tool::Brush, &[], "Cancel");
    assert_eq!(relaunched, [Some(true), Some(true), Some(true)], "after a restart");
}
