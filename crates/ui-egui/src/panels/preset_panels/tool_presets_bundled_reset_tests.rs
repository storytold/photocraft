//! #31884: a built-in or bundled tool preset names only the options that differ from its tool's defaults, and choosing
//! it puts the tool's other options back to them, whatever was set before. Other tools' options stay.

use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::{PRINT_SIZE_SET, TYPE_SET};
use serde_json::{Value, json};

use super::{NOT_IN_PRESETS, select};
use crate::PhotocraftApp;
use crate::state::{Tool, ToolOptions, TypeColor};
use crate::tool_reset::PER_TOOL_FIELDS;

/// An app with every built-in and bundled preset in its list.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    for set in [PRINT_SIZE_SET, TYPE_SET] {
        app.run("tool.presets.loadSet", json!({"set": set, "mode": "append"})).unwrap();
    }
    app
}

fn options(app: &PhotocraftApp) -> serde_json::Map<String, Value> {
    serde_json::to_value(&app.ui.tool_options).unwrap().as_object().unwrap().clone()
}

/// Every bool turned over and every number changed.
fn disturb(value: &mut Value) {
    match value {
        Value::Bool(b) => *b = !*b,
        Value::Number(n) => *value = n.as_u64().map_or_else(|| json!(n.as_f64().unwrap() + 1.0), |n| json!(n + 1)),
        Value::Object(map) => map.values_mut().for_each(disturb),
        _ => {}
    }
}

/// Options that differ from the defaults in every tool, as they are while `chosen` is in hand.
fn disturbed(chosen: Tool) -> ToolOptions {
    let mut start = ToolOptions::default();
    start.sync_shape_stroke(chosen);
    let mut value = serde_json::to_value(start).unwrap();
    // The stroke memory of the pen and shape tools is no option: flipped alone, it would swap their strokes.
    let group = value.as_object_mut().unwrap().remove("shape_stroke_memory").unwrap();
    disturb(&mut value);
    value["shape_stroke_memory"] = group;
    let mut options: ToolOptions = serde_json::from_value(value).unwrap();
    for tool in Tool::ALL {
        options.set_selection_mode(tool, 2);
        if ToolOptions::has_feather(tool) {
            options.set_feather(tool, 7.0);
        }
        if ToolOptions::has_selection_anti_alias(tool) {
            options.set_selection_anti_alias(tool, false);
        }
    }
    options.type_color = Some(TypeColor { color: [1.0, 0.0, 0.0, 1.0], foreground: [0.0, 0.0, 0.0, 1.0] });
    options
}

#[test]
fn every_bundled_preset_gives_the_same_options_whatever_was_set_before() {
    let mut app = app();
    let presets = app.session.presets().tool_presets.clone();
    for preset in presets {
        let tool = Tool::from_name(&preset.tool).unwrap();
        *app.ui.tool_options = ToolOptions::default();
        assert!(select(&mut app, &preset.name));
        let from_defaults = options(&app);

        *app.ui.tool_options = disturbed(tool);
        let before = options(&app);
        assert!(select(&mut app, &preset.name));
        let after = options(&app);

        let own: Vec<&str> = crate::tool_reset::option_keys(tool).iter().copied().filter(|key| !NOT_IN_PRESETS.contains(key)).collect();
        let sample_all = crate::tool_reset::sample_all_key(tool);
        for (key, value) in &after {
            let name = &preset.name;
            if own.contains(&key.as_str()) {
                assert_eq!(value, &from_defaults[key], "{name}: {key}");
            } else if key == "selection_modes" || PER_TOOL_FIELDS.contains(&key.as_str()) {
                // An entry at its default may be left out, so every tool that has one before or after is compared.
                for of in value.as_object().unwrap().keys().chain(before[key].as_object().unwrap().keys()) {
                    let own = if key == "sample_all" { sample_all.as_deref() == Some(of) } else { tool.id() == of };
                    let expected = if own { &from_defaults } else { &before };
                    assert_eq!(value.get(of), expected[key].get(of), "{name}: {key} of {of}");
                }
            } else {
                assert_eq!(value, &before[key], "{name}: {key} is not this tool's");
            }
        }
        assert_eq!(app.ui.tool_options.selection_mode(tool), 0, "{}: New Selection", preset.name);
    }
}

#[test]
fn square_selection_takes_the_feather_back() {
    let mut app = app();
    app.ui.tool = Tool::RectMarquee;
    app.ui.tool_options.set_feather(Tool::RectMarquee, 20.0);
    assert!(select(&mut app, "Square Selection"));
    assert_eq!(app.ui.tool_options.feather(Tool::RectMarquee), 0.0);
    assert_eq!(app.ui.tool_options.rect_marquee.style, "fixedRatio");
}

/// The size goes with the frame it gave.
#[test]
fn crop_keeping_pixels_after_a_print_size_has_no_size() {
    let mut app = app();
    app.ui.tool = Tool::Crop;
    crate::canvas::testing::frame(&mut app);
    assert!(select(&mut app, "Crop Keeping Pixels"));
    let without_size = app.ui.tool_options.crop.clone();
    assert!(select(&mut app, "Crop 4 x 6 in"));
    assert_ne!(app.ui.tool_options.crop, without_size);
    assert!(select(&mut app, "Crop Keeping Pixels"));
    assert_eq!(app.ui.tool_options.crop, without_size);
}

/// The brush of a brush tool's preset, chosen from the tool itself and from another one, whose brush stays.
#[test]
fn a_bundled_preset_resets_its_tools_brush_alone() {
    for (name, tool, size) in [("Healing 30 px", Tool::Healing, 30.0), ("Background Eraser Once 40 px", Tool::BackgroundEraser, 40.0)] {
        for from in [tool, Tool::Brush] {
            let mut app = app();
            let set = |app: &mut PhotocraftApp, tool: Tool, brush: Value| {
                crate::tool_memory::select(app, tool);
                crate::paint_mouse::sync_tool_brush(app);
                app.run("tools.setBrush", brush).unwrap();
            };
            set(&mut app, Tool::Brush, json!({"size": 77, "spacing": 0.9}));
            set(&mut app, tool, json!({"size": 5, "spacing": 0.8, "roundness": 0.3, "opacity": 0.4, "pressureSize": true}));
            crate::tool_memory::select(&mut app, from);
            crate::paint_mouse::sync_tool_brush(&mut app);
            app.ui.tool_options.healing_aligned = true;
            app.ui.tool_options.adjustment_brush_followed = Some(42);

            assert!(select(&mut app, name));
            let mut expected = crate::paint_mouse::fresh_brush(tool, &app.session.tools.brush);
            (expected.size, expected.hardness) = (size, 1.0);
            assert_eq!(*app.session.tools.brush, expected, "{name} from {from:?}");
            assert_eq!(app.ui.tool_options.healing_aligned, tool != Tool::Healing, "{name}: Healing Brush options without any named");
            assert_eq!(app.ui.tool_options.adjustment_brush_followed, Some(42), "{name}: the Adjustment Brush's followed layer stays");

            crate::tool_memory::select(&mut app, Tool::Brush);
            crate::paint_mouse::sync_tool_brush(&mut app);
            assert_eq!((app.session.tools.brush.size, app.session.tools.brush.spacing), (77.0, 0.9), "{name}: the Brush tool's own");
        }
    }
}

/// Renamed and read back from the saved list, a bundled preset is still one.
#[test]
fn a_renamed_bundled_preset_still_resets_after_a_restart() {
    let mut app = app();
    app.run("tool.presets.edit", json!({"action": "rename", "preset": "Selection A4 210 x 297 mm", "name": "Mine"})).unwrap();
    let saved = serde_json::to_string(&app.session.presets().tool_presets).unwrap();
    app.session.presets_mut().tool_presets = serde_json::from_str(&saved).unwrap();
    app.ui.tool_options.set_feather(Tool::RectMarquee, 20.0);
    assert!(select(&mut app, "Mine"));
    assert_eq!(app.ui.tool_options.feather(Tool::RectMarquee), 0.0);
}

/// A preset a user or an older build saved without an option leaves that option alone.
#[test]
fn a_users_partial_preset_leaves_the_options_it_does_not_name() {
    let mut app = app();
    app.run("tool.presets.new", json!({"name": "Mine", "tool": "rectMarquee", "options": {"toolOptions": {"marquee_style": "fixedRatio"}}})).unwrap();
    app.ui.tool_options.set_feather(Tool::RectMarquee, 20.0);
    assert!(select(&mut app, "Mine"));
    assert_eq!(app.ui.tool_options.feather(Tool::RectMarquee), 20.0);
    assert_eq!(app.ui.tool_options.rect_marquee.style, "fixedRatio");
}
