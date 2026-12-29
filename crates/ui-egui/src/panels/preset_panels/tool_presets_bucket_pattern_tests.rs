//! #31827: a Paint Bucket preset whose Source is Pattern keeps its pattern; any other preset leaves the current pattern alone.

use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{new_params, select};
use crate::PhotocraftApp;
use crate::panels::options_bar::fill::{bucket_pattern, select_bucket_pattern};
use crate::state::Tool;

fn app(pattern_source: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PaintBucket;
    app.ui.tool_options.bucket_fill_pattern = pattern_source;
    app
}

fn current(app: &PhotocraftApp) -> String {
    bucket_pattern(app).unwrap().display_name().to_owned()
}

/// The + button's preset of the Paint Bucket as it is set now.
fn save(app: &mut PhotocraftApp) -> String {
    app.run("tool.presets.new", new_params(app, Tool::PaintBucket)).unwrap()["name"].as_str().unwrap().to_owned()
}

#[test]
fn choosing_a_pattern_preset_brings_its_pattern_back_and_leaves_the_document_alone() {
    let mut app = app(true);
    select_bucket_pattern(&mut app, "Dots");
    let name = save(&mut app);
    select_bucket_pattern(&mut app, "Grid");
    app.run("pattern.presets.apply", json!({})).unwrap();
    app.ui.tool_options.bucket_fill_pattern = false;
    app.ui.tool = Tool::Brush;
    let steps = app.session.active().unwrap().history.entries().len();
    assert!(select(&mut app, &name));
    assert_eq!(app.ui.tool, Tool::PaintBucket);
    assert!(app.ui.tool_options.bucket_fill_pattern);
    assert_eq!(current(&app), "Dots");
    assert_eq!(app.session.active().unwrap().history.entries().len(), steps, "the active pattern fill layer is not edited");
}

/// Before any pick the bar shows the library's first pattern: the preset holds that one.
#[test]
fn a_preset_made_before_any_pick_holds_the_pattern_the_bar_shows() {
    let mut app = app(true);
    app.session.presets_mut().pattern = None;
    let shown = current(&app);
    let name = save(&mut app);
    let other = app.session.patterns.items.last().unwrap().id.clone();
    select_bucket_pattern(&mut app, &other);
    assert_ne!(current(&app), shown);
    assert!(select(&mut app, &name));
    assert_eq!(current(&app), shown);
}

#[test]
fn a_foreground_preset_leaves_the_current_pattern_alone() {
    let mut app = app(false);
    select_bucket_pattern(&mut app, "Dots");
    let name = save(&mut app);
    select_bucket_pattern(&mut app, "Grid");
    app.ui.tool_options.bucket_fill_pattern = true;
    assert!(select(&mut app, &name));
    assert!(!app.ui.tool_options.bucket_fill_pattern);
    assert_eq!(current(&app), "Grid");
}

/// A preset of an older build has no pattern; a stored one may be deleted, damaged or on another tool's preset. An
/// imported preset may hold one beside the Foreground source, no Source, or options that do not load.
#[test]
fn a_preset_without_a_usable_pattern_leaves_the_current_one() {
    let mut app = app(true);
    select_bucket_pattern(&mut app, "Dots");
    let dots = bucket_pattern(&app).unwrap().id.clone();
    select_bucket_pattern(&mut app, "Grid");
    let cases: [(Tool, Value); 7] = [
        (Tool::PaintBucket, json!({"bucket_fill_pattern": true})),
        (Tool::PaintBucket, json!({"bucket_fill_pattern": true, "bucket_pattern": "no such pattern"})),
        (Tool::PaintBucket, json!({"bucket_fill_pattern": true, "bucket_pattern": 7})),
        (Tool::Hand, json!({"bucket_pattern": dots})),
        (Tool::PaintBucket, json!({"bucket_fill_pattern": false, "bucket_pattern": dots})),
        (Tool::PaintBucket, json!({"bucket_pattern": dots})),
        (Tool::PaintBucket, json!({"bucket_fill_pattern": true, "bucket_pattern": dots, "tolerance": "damaged"})),
    ];
    for (i, (tool, options)) in cases.into_iter().enumerate() {
        let name = format!("Case {i}");
        app.run("tool.presets.new", json!({"name": name, "tool": tool.id(), "options": {"toolOptions": options}})).unwrap();
        assert!(select(&mut app, &name), "{name}");
        assert_eq!(app.ui.tool, tool, "{name}");
        assert_eq!(current(&app), "Grid", "{name}");
    }
}
