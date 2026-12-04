//! Generated flat RGB fills exercise the Eyedropper clipboard commands at each document depth.

use craft::keymap::Mods;
use serde_json::json;

use super::{EYEDROPPER_COPY_HEX, EYEDROPPER_COPY_HTML, choose, open_at};
use crate::{PhotocraftApp, state::Tool};

fn copied(app: &mut PhotocraftApp, command: &str) -> Vec<String> {
    assert!(open_at(app, Tool::Eyedropper, Mods::NONE, egui::pos2(2.0, 2.0), [3.0, 3.0], None));
    let ctx = app.ctx().clone();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| choose(app, ui.ctx(), command));
    output.textures_delta.clear();
    output
        .platform_output
        .commands
        .into_iter()
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn eyedropper_copy_switches_to_linear_components_only_at_32_bits() {
    for (color, linear) in [("808080", "373737"), ("ff8000", "ff3700"), ("0000ff", "0000ff")] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": format!("#{color}")})).unwrap();
        app.ui.tool = Tool::Eyedropper;

        for (depth, expected) in [("image.mode.bits8", color), ("image.mode.bits16", color), ("image.mode.bits32", linear)] {
            app.run(depth, json!({})).unwrap();
            assert_eq!(copied(&mut app, EYEDROPPER_COPY_HEX), [expected], "{color}, {depth}");
            assert_eq!(copied(&mut app, EYEDROPPER_COPY_HTML), [format!("color=\"#{expected}\"")], "{color}, {depth}");
        }
    }
}
