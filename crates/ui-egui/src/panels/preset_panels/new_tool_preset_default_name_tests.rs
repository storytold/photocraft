//! The suggested Brush tool preset name follows the tip (#25427): Hard or Soft, Round or Elliptical, and a sampled tip's
//! own name without a size.

use photocraft_engine::paint::brush::TipShape;
use serde_json::json;

use super::default_name;
use crate::PhotocraftApp;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app
}

fn round(app: &mut PhotocraftApp, size: u32, hardness: f32, roundness: f32) -> String {
    app.run("tools.setBrush", json!({"brush": {"size": size, "hardness": hardness, "roundness": roundness}})).unwrap();
    assert!(matches!(&*app.session.tools.brush.tip, TipShape::Round));
    default_name(app, Tool::Brush)
}

#[test]
fn a_round_tip_is_named_hard_or_soft_and_round_or_elliptical() {
    let mut app = app();
    assert_eq!(round(&mut app, 37, 0.8, 0.6), "Brush Tool Hard Elliptical 37 1");
    assert_eq!(round(&mut app, 37, 0.8, 1.0), "Brush Tool Hard Round 37 1");
    assert_eq!(round(&mut app, 13, 0.0, 1.0), "Brush Tool Soft Round 13 1");
    assert_eq!(round(&mut app, 13, 0.0, 0.6), "Brush Tool Soft Elliptical 13 1");
}

#[test]
fn a_sampled_tip_is_named_after_itself_without_the_size() {
    let mut app = app();
    app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    assert!(!matches!(&*app.session.tools.brush.tip, TipShape::Round), "Chalk has a sampled tip");
    let size = app.session.tools.brush.size;
    let name = default_name(&app, Tool::Brush);
    assert_eq!(name, "Brush Tool Chalk 1");
    assert!(!name.contains(&size.to_string()), "{name}");
}

#[test]
fn the_number_counts_presets_with_exactly_that_name() {
    let mut app = app();
    let first = round(&mut app, 37, 0.8, 0.6);
    app.run("tool.presets.new", json!({"name": first, "tool": "brush"})).unwrap();
    assert_eq!(default_name(&app, Tool::Brush), "Brush Tool Hard Elliptical 37 2");
    assert_eq!(round(&mut app, 37, 0.8, 1.0), "Brush Tool Hard Round 37 1", "another tip's name takes nothing");

    app.run("tools.setBrush", json!({"preset": "Chalk"})).unwrap();
    app.run("tool.presets.new", json!({"name": "Brush Tool Chalk 1", "tool": "brush"})).unwrap();
    assert_eq!(default_name(&app, Tool::Brush), "Brush Tool Chalk 2");
}
