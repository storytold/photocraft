//! #29319: Stroke Path uses the settings in the chosen tool's options bar (Exposure, Strength, Opacity, Mode, Sample…),
//! as a stroke drawn by hand with that tool does, whichever tool is active when its dialog is confirmed.

use craft::keymap::Mods;
use photocraft_color::BlendMode;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::pen_dialogs::stroke;
use crate::PhotocraftApp;
use crate::state::Tool;

const LINE: [[f64; 3]; 2] = [[40.0, 50.0, 1.0], [160.0, 50.0, 1.0]];

/// Brown left of x = 100 and light blue right of it, with an open straight Work Path across at y = 50. The History
/// Brush's source is the white document it was made from.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    for (x, color) in [(0, "#a05040"), (100, "#90c8f0")] {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 100, "height": 100})).unwrap();
        app.run("edit.fill", json!({"color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[40, 50], [160, 50]]}]}})).unwrap();
    app.run("cloneSource.set", json!({"source": [130, 20]})).unwrap();
    app
}

/// Picks `tool`, as a frame after the click does.
fn pick(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(app);
}

/// Picks `tool` with a hard 20 px tip and sets its options with `set`.
fn set_up(app: &mut PhotocraftApp, tool: Tool, set: fn(&mut PhotocraftApp)) {
    pick(app, tool);
    app.run("tools.setBrush", json!({"brush": {"size": 20, "hardness": 100, "smoothing": {"enabled": false}}})).unwrap();
    set(app);
}

fn pixels(app: &PhotocraftApp) -> Vec<[f32; 4]> {
    let st = app.session.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let mut out = vec![[0.0; 4]; 200 * 100];
    surf.read_rgba_into(Rect::new(0, 0, 200, 100), &mut out);
    out
}

/// The pixel at `x` on the path, in 0..255.
fn on_path(app: &PhotocraftApp, x: usize) -> [u32; 4] {
    pixels(app)[50 * 200 + x].map(|v| (v * 255.0).round() as u32)
}

fn stroke_path(app: &mut PhotocraftApp, tool: &str) {
    stroke(app, json!({"name": "work", "tool": tool, "simulatePressure": false})).unwrap_or_else(|e| panic!("{tool}: {e}"));
}

/// The picture after Stroke Path with `key`, confirmed while `active` is the tool.
fn stroked(key: &str, tool: Tool, set: fn(&mut PhotocraftApp), active: Tool) -> Vec<[f32; 4]> {
    let mut app = app();
    set_up(&mut app, tool, set);
    pick(&mut app, active);
    stroke_path(&mut app, key);
    pixels(&app)
}

/// The picture after a stroke by hand along the same line.
fn drawn(tool: Tool, set: fn(&mut PhotocraftApp)) -> Vec<[f32; 4]> {
    let mut app = app();
    set_up(&mut app, tool, set);
    if tool == Tool::BackgroundEraser {
        crate::eraser_ui::finish_stroke(&mut app, tool, &LINE, true, false, false);
    } else {
        assert!(crate::retouch_ui::finish_stroke(&mut app, tool, &LINE, Mods::NONE, true));
    }
    assert!(!app.ui.status_error, "{tool:?}: {}", app.ui.status);
    pixels(&app)
}

/// The largest difference between two pictures, in 0..255.
fn difference(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(a, b)| a.iter().zip(b)).map(|(a, b)| (a - b).abs() * 255.0).fold(0.0, f32::max)
}

type Case = (&'static str, Tool, &'static str, fn(&mut PhotocraftApp));

/// Each tool with settings away from its defaults, one or two at a time so that none hides another.
const CASES: &[Case] = &[
    ("dodge", Tool::Dodge, "Exposure", |a| a.ui.tool_options.dodge.exposure = 10.0),
    ("dodge", Tool::Dodge, "Range, Protect Tones", |a| {
        a.ui.tool_options.dodge.range = "highlights".into();
        a.ui.tool_options.dodge.protect_tones = false;
    }),
    ("burn", Tool::Burn, "Exposure", |a| a.ui.tool_options.burn.exposure = 10.0),
    ("burn", Tool::Burn, "Range", |a| a.ui.tool_options.burn.range = "shadows".into()),
    ("sponge", Tool::Sponge, "Flow", |a| a.ui.tool_options.sponge_flow = 90.0),
    ("sponge", Tool::Sponge, "Vibrance", |a| a.ui.tool_options.vibrance = false),
    ("blur", Tool::Blur, "Strength", |a| a.ui.tool_options.strength = 100.0),
    ("blur", Tool::Blur, "Mode", |a| a.ui.tool_options.blur_mode = BlendMode::Darken),
    ("sharpen", Tool::Sharpen, "Strength", |a| {
        a.ui.tool_options.sharpen_strength = 100.0;
        a.ui.tool_options.protect_detail = false;
    }),
    ("smudge", Tool::Smudge, "Strength", |a| a.ui.tool_options.smudge_strength = 100.0),
    ("smudge", Tool::Smudge, "Finger Painting", |a| a.ui.tool_options.finger_painting = true),
    ("cloneStamp", Tool::CloneStamp, "Opacity", |a| a.session.tools.brush.opacity = 0.3),
    ("cloneStamp", Tool::CloneStamp, "Flow", |a| a.session.tools.brush.flow = 0.2),
    ("cloneStamp", Tool::CloneStamp, "Mode", |a| a.session.tools.brush.mode = BlendMode::Multiply),
    ("patternStamp", Tool::PatternStamp, "Opacity", |a| a.session.tools.brush.opacity = 0.3),
    ("patternStamp", Tool::PatternStamp, "Mode", |a| a.session.tools.brush.mode = BlendMode::Multiply),
    ("patternStamp", Tool::PatternStamp, "Scale, Angle", |a| {
        a.ui.tool_options.pattern_stamp_scale = 250.0;
        a.ui.tool_options.pattern_stamp_angle = 30.0;
    }),
    ("healingBrush", Tool::Healing, "Mode", |a| a.session.tools.brush.mode = BlendMode::Multiply),
    ("healingBrush", Tool::Healing, "Replace", |a| a.ui.tool_options.healing_replace = true),
    ("healingBrush", Tool::Healing, "Source: Pattern", |a| a.ui.tool_options.healing_source = "pattern".into()),
    ("historyBrush", Tool::HistoryBrush, "Opacity", |a| a.session.tools.brush.opacity = 0.1),
    ("historyBrush", Tool::HistoryBrush, "Mode", |a| a.session.tools.brush.mode = BlendMode::Multiply),
    ("historyBrush", Tool::HistoryBrush, "Behind", |a| a.session.tools.brush.behind = true),
    ("colorReplacement", Tool::ColorReplacement, "Mode", |a| {
        a.session.tools.foreground = [0.1, 0.6, 0.1, 1.0];
        a.ui.tool_options.cr_mode = "luminosity".into();
    }),
    ("colorReplacement", Tool::ColorReplacement, "Sampling, Tolerance", |a| {
        a.session.tools.foreground = [0.1, 0.6, 0.1, 1.0];
        a.ui.tool_options.cr_sampling = "once".into();
        a.ui.tool_options.cr_tolerance = 5.0;
    }),
    ("backgroundEraser", Tool::BackgroundEraser, "Sampling", |a| a.ui.tool_options.bg_sampling = "once".into()),
    ("backgroundEraser", Tool::BackgroundEraser, "Protect Foreground Color", |a| {
        a.session.tools.foreground = [160.0 / 255.0, 80.0 / 255.0, 64.0 / 255.0, 1.0];
        a.ui.tool_options.bg_protect_fg = true;
    }),
];

#[test]
fn each_tool_strokes_the_path_as_by_hand_with_its_own_settings() {
    for &(key, tool, what, set) in CASES {
        let path = stroked(key, tool, set, Tool::Pen);
        assert!(difference(&path, &drawn(tool, set)) < 1.0, "{key}, {what}: not the stroke by hand");
        assert!(difference(&path, &pixels(&app())) > 1.0 || matches!(what, "Behind" | "Mode"), "{key}, {what}: nothing was painted");
        for active in [tool, Tool::Brush, Tool::Eraser, Tool::Healing, Tool::CloneStamp] {
            assert!(difference(&path, &stroked(key, tool, set, active)) < 1.0, "{key}, {what}: {active:?} active changes the stroke");
        }
    }
}

/// The issue's case: on grey 128, a lower Exposure lightens less, along a path as much as by hand.
#[test]
fn dodge_follows_its_exposure() {
    let on_grey = |exposure: f32, by_hand: bool| {
        let mut app = app();
        app.run("edit.fill", json!({"color": "#808080"})).unwrap();
        set_up(&mut app, Tool::Dodge, |_| ());
        app.ui.tool_options.dodge.exposure = exposure;
        if by_hand {
            assert!(crate::retouch_ui::finish_stroke(&mut app, Tool::Dodge, &LINE, Mods::NONE, true));
        } else {
            pick(&mut app, Tool::Pen);
            stroke_path(&mut app, "dodge");
        }
        on_path(&app, 100)
    };
    let [low, high] = [10.0, 50.0].map(|exposure| {
        let by_hand = on_grey(exposure, true);
        assert_eq!(on_grey(exposure, false), by_hand, "{exposure} % along the path");
        by_hand[0]
    });
    assert!(128 < low && low < high, "{low} at 10 %, {high} at 50 %");
}

/// Another tool's settings and brush stay out of the stroke, and the active tool keeps its own.
#[test]
fn another_tools_settings_do_not_change_the_stroke() {
    let plain = stroked("dodge", Tool::Dodge, |_| (), Tool::Pen);
    let mut app = app();
    set_up(&mut app, Tool::Dodge, |_| ());
    set_up(&mut app, Tool::Burn, |a| {
        a.ui.tool_options.burn.exposure = 100.0;
        a.ui.tool_options.burn.range = "shadows".into();
        a.session.tools.brush.opacity = 0.2;
        a.session.tools.brush.mode = BlendMode::Multiply;
    });
    let live = (*app.session.tools.brush).clone();
    stroke_path(&mut app, "dodge");
    assert!(difference(&plain, &pixels(&app)) < 1.0);
    assert_eq!(*app.session.tools.brush, live, "the Burn tool's brush is the live one again");
}

/// The settings are part of the recorded command, so an action repeats the stroke; the Brush, Pencil, Eraser and Mixer
/// Brush record what they did before.
#[test]
fn the_recorded_command_holds_the_settings_and_nothing_of_the_pointer() {
    for (key, extra) in [("brush", false), ("pencil", false), ("eraser", false), ("mixerBrush", false), ("backgroundEraser", true), ("patternStamp", true)] {
        let mut app = app();
        stroke_path(&mut app, key);
        let (command, params) = app.session.journal.last().cloned().unwrap();
        assert_eq!(command, "path.stroke");
        let keys: Vec<&String> = params.as_object().unwrap().keys().collect();
        assert_eq!(keys.len() > 3, extra, "{key}: {keys:?}");
        for own in ["points", "seed", "target", "wrap"] {
            assert!(params.get(own).is_none(), "{key} records `{own}`");
        }
    }
    let mut app = app();
    set_up(&mut app, Tool::Dodge, |a| a.ui.tool_options.dodge.exposure = 10.0);
    stroke_path(&mut app, "dodge");
    let first = pixels(&app);
    let (command, params): (String, Value) = app.session.journal.last().cloned().unwrap();
    app.run("edit.undo", json!({})).unwrap();
    app.ui.tool_options.dodge.exposure = 50.0;
    app.run(&command, params).unwrap();
    assert_eq!(difference(&first, &pixels(&app)), 0.0, "the replayed stroke");
}

/// Source: Pattern needs no source point, by hand or along a path.
#[test]
fn healing_from_a_pattern_asks_for_no_source_point() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[20, 50], [80, 50]]}]}})).unwrap();
    app.ui.tool_options.healing_source = "pattern".into();
    let revision = app.session.active().unwrap().revision;
    stroke_path(&mut app, "healingBrush");
    assert_ne!(app.session.active().unwrap().revision, revision);
    // The Clone Stamp still needs one, whatever the Healing Brush's Source says.
    assert!(stroke(&mut app, json!({"name": "work", "tool": "cloneStamp"})).unwrap_err().starts_with("No source point is set."));
}
