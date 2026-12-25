//! #31825: a Type tool preset stores the text colour, and choosing it sets the colour of new type without
//! changing the foreground colour.

use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::ToolPreset;
use serde_json::{Value, json};

use super::{new_params, select};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

fn set_foreground(app: &mut PhotocraftApp, color: [f32; 4]) {
    app.run("tools.setColors", json!({"foreground": color})).unwrap();
}

/// A Type preset saved with a red text colour, chosen again after the colour changed to blue.
fn chosen() -> (Box<PhotocraftApp>, String) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    set_foreground(&mut app, RED);
    let params = new_params(&app, Tool::Type);
    let name = app.run("tool.presets.new", params).unwrap()["name"].as_str().unwrap().to_owned();
    set_foreground(&mut app, BLUE);
    assert_eq!(shown(&app), BLUE);
    assert!(select(&mut app, &name));
    (app, name)
}

/// The colour of new type, as the options bar's well shows it.
fn shown(app: &PhotocraftApp) -> [f32; 4] {
    crate::type_tool::new_type_color(app, &app.ui.tool_options)
}

/// Types on the canvas with the tool in hand; the colour of the new layer's characters.
fn typed(app: &mut PhotocraftApp) -> [u8; 4] {
    tool_event(app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 100.0, y: 100.0 }, egui::Modifiers::NONE);
    let id = photocraft_doc::LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    let photocraft_doc::LayerContent::Text(text) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("no type layer") };
    text.char_runs()[0].style.color.to_rgba8()
}

#[test]
fn new_text_takes_the_presets_colour_and_the_foreground_stays() {
    let (mut app, _) = chosen();
    assert_eq!(shown(&app), RED);
    assert_eq!(typed(&mut app), [255, 0, 0, 255]);
    assert_eq!(app.session.tools.foreground, BLUE);
}

#[test]
fn a_new_foreground_or_reset_tool_ends_the_presets_colour() {
    // The first foreground coming back does not bring the preset's colour back.
    let (mut app, name) = chosen();
    set_foreground(&mut app, [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(shown(&app), [0.0, 1.0, 0.0, 1.0]);
    set_foreground(&mut app, BLUE);
    assert_eq!(shown(&app), BLUE);

    // Picking the foreground's own colour again.
    assert!(select(&mut app, &name));
    assert_eq!(shown(&app), RED);
    crate::apply_color::foreground_changed(&mut app, None);
    assert_eq!(shown(&app), BLUE);

    assert!(select(&mut app, &name));
    crate::tool_reset::reset_options(&mut app.ui.tool_options, Tool::Type);
    assert_eq!(shown(&app), BLUE);
}

/// Presets saved before the colour was stored, damaged ones and other tools' presets.
#[test]
fn presets_without_a_usable_colour_leave_it_alone() {
    let (mut app, _) = chosen();
    let add = |app: &mut PhotocraftApp, name: &str, tool: &str, options: Value| {
        app.session.presets_mut().tool_presets.push(ToolPreset { name: name.into(), tool: tool.into(), options: json!({"toolOptions": options}) });
    };
    add(&mut app, "Old", "type", json!({"type_align": "right"}));
    add(&mut app, "Null", "type", json!({"type_align": "center", "type_color": null}));
    add(&mut app, "Short", "type", json!({"type_align": "right", "type_color": [0.0, 1.0]}));
    add(&mut app, "Huge", "type", json!({"type_align": "center", "type_color": [1e100, 0.0, 0.0, 1.0]}));
    add(&mut app, "Hand", "hand", json!({"type_color": [0.0, 1.0, 0.0, 1.0]}));
    for (name, align) in [("Old", "right"), ("Null", "center"), ("Short", "right"), ("Huge", "center"), ("Hand", "center")] {
        assert!(select(&mut app, name), "{name}");
        assert_eq!(app.ui.tool_options.type_align, align, "{name}");
        assert_eq!(shown(&app), RED, "{name}");
    }
}

/// The Color Picker of the options bar's well starts at the colour the well shows; its OK sets the foreground, as before.
#[test]
fn the_wells_picker_starts_at_the_presets_colour() {
    let (mut app, _) = chosen();
    let id = crate::type_tool::open_color_picker(&mut app, [1.0, 0.0, 0.0]);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.tools.foreground, RED);
    assert_eq!(shown(&app), RED);
}
