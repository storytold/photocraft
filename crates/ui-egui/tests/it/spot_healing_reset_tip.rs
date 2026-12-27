//! #12560: the Spot Healing Brush's first use takes its measured tip and nothing else from the default brush. Its reset
//! tip and its place among the other tools' tips are checked in `reset_tip_tests.rs`.

use photocraft_ui_egui::{PhotocraftApp, Tool};
use serde_json::json;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.sync_views();
    app
}

/// Pick `tool`, and swap its brush in as a frame does.
fn pick(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    photocraft_ui_egui::paint_mouse::sync_tool_brush(app);
    app.sync_views();
}

fn tip(app: &mut PhotocraftApp) -> [f64; 5] {
    let b = app.run("brush.get", json!({})).unwrap();
    ["size", "hardness", "spacing", "angle", "roundness"].map(|k| (b[k].as_f64().unwrap() * 1e4).round() / 1e4)
}

/// A tip that is neither default nor the Spot Healing Brush's, so a reset has something to undo.
fn scramble(app: &mut PhotocraftApp) {
    let b = &mut app.session.tools.brush;
    (b.size, b.hardness, b.spacing, b.angle, b.roundness) = (57.0, 0.4, 0.6, 30.0, 0.5);
}

const SPOT_HEALING_TIP: [f64; 5] = [19.0, 1.0, 0.25, 0.0, 1.0];

#[test]
fn a_first_use_keeps_the_current_brushs_other_settings() {
    // Only the tip was measured. Settings that shape the heal stay the current brush's, as before:
    // Pressure for Size and a Dual Brush, which keeps its ratio to the tip.
    let mut app = app();
    pick(&mut app, Tool::Pencil);
    scramble(&mut app);
    let b = &mut app.session.tools.brush;
    b.pressure_size = true;
    (b.dual_brush.enabled, b.dual_brush.size) = (true, 114.0);
    b.spacing_enabled = false;
    pick(&mut app, Tool::SpotHealing);
    assert_eq!(tip(&mut app), SPOT_HEALING_TIP);
    let b = &app.session.tools.brush;
    assert!(b.pressure_size, "Pressure for Size kept");
    assert!((b.dual_brush.size - 38.0).abs() < 1e-3, "dual brush 114 px at 57 px scales to 38 px at 19 px: {}", b.dual_brush.size);
    // The measured 25 % spacing only takes effect with Spacing on.
    assert!(b.spacing_enabled);
}

#[test]
fn a_first_use_after_a_sampled_tip_starts_round() {
    use photocraft_engine::paint::{GrayTile, TipShape};
    let mut app = app();
    pick(&mut app, Tool::Pencil);
    app.session.tools.brush.tip = TipShape::Sampled(GrayTile::from_fn(8, 6, |x, y| ((x + y) % 2) as f32)).into();
    pick(&mut app, Tool::SpotHealing);
    assert!(matches!(*app.session.tools.brush.tip, TipShape::Round), "a round tip, not the sampled one");
    assert_eq!(tip(&mut app), SPOT_HEALING_TIP);
}
