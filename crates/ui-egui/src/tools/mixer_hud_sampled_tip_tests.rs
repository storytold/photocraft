//! #17737: Mixer Brush sampled tip — vertical HUD drag changes nothing; readout is Diameter / Opacity.

use photocraft_paint::{GrayTile, TipShape};
use serde_json::json;

use super::*;

use crate::canvas::{ToolEvent, testing};

fn chalk_tip() -> TipShape {
    TipShape::Sampled(GrayTile::from_fn(16, 16, |x, y| {
        let cx = x as f32 - 7.5;
        let cy = y as f32 - 7.5;
        let d = (cx * cx + cy * cy).sqrt();
        (1.0 - (d / 8.0).clamp(0.0, 1.0)).clamp(0.0, 1.0)
    }))
}

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.5, "opacity": 1.0}})).unwrap();
    *app.session.tools.brush.tip = chalk_tip();
    app.ui.tool = tool;
    app.session.prefs.edit(|p| p.tools.vary_round_brush_hardness_on_hud = true);
    app.sync_views();
    testing::on_a_mac(&app);
    app
}

fn chord() -> egui::Modifiers {
    egui::Modifiers { alt: true, ctrl: true, ..Default::default() }
}

fn readout(app: &mut PhotocraftApp, ev: ToolEvent) -> Vec<(String, String)> {
    crate::canvas::tool_event_response(app, ev, chord())
        .readout
        .map(|r| r.rows.into_iter().map(|(label, value)| (label.as_str().to_owned(), value)).collect())
        .unwrap_or_default()
}

fn values(rows: &[(String, String)]) -> Vec<&str> {
    rows.iter().map(|(_, value)| value.as_str()).collect()
}

#[test]
fn mixer_sampled_readout_is_diameter_and_opacity() {
    let mut a = app(Tool::MixerBrush);
    let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    assert_eq!(got, vec![("Diameter:".to_owned(), "40 px".to_owned()), ("Opacity:".to_owned(), "100%".to_owned())]);
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 50.0 });
}

#[test]
fn mixer_sampled_vertical_drag_changes_nothing() {
    let mut a = app(Tool::MixerBrush);
    let hard = a.session.tools.brush.hardness;
    let opacity = a.session.tools.brush.opacity;
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    let up = readout(&mut a, ToolEvent::Move { x: 100.0, y: 0.0, pressure: 1.0 });
    assert_eq!(values(&up), vec!["40 px", "100%"], "vertical leaves diameter and opacity");
    assert_eq!(a.session.tools.brush.hardness, hard);
    assert_eq!(a.session.tools.brush.opacity, opacity);
    let right = readout(&mut a, ToolEvent::Move { x: 125.0, y: 0.0, pressure: 1.0 });
    assert_eq!(values(&right)[0], "90 px", "horizontal still sets diameter at 2 px per screen px");
    assert_eq!(a.session.tools.brush.hardness, hard);
    assert_eq!(a.session.tools.brush.opacity, opacity);
    readout(&mut a, ToolEvent::Up { x: 125.0, y: 0.0 });
}

#[test]
fn round_mixer_tip_keeps_hardness_drag() {
    let mut a = app(Tool::MixerBrush);
    *a.session.tools.brush.tip = TipShape::Round;
    a.session.tools.brush.hardness = 0.5;
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    let down = readout(&mut a, ToolEvent::Move { x: 100.0, y: 70.0, pressure: 1.0 });
    assert_eq!(values(&down)[1], "55%", "round tip still varies hardness");
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 70.0 });
}

/// The old check looked at a coverage closure the falloff never consults for its core ring, which is always full
/// (it passed while the preview was a filled disc). What matters is what the falloff covers.
#[test]
fn mixer_sampled_preview_is_an_outline_without_fill() {
    let sampled = preview_falloff(true, 20.0, 0.5);
    assert_eq!(sampled.reach(), 0.0, "the falloff covers no area, so only the preview's ring at the diameter is drawn");
    assert_eq!(sampled.core(), 0.0, "and has no solid core");
    let round = preview_falloff(false, 20.0, 0.5);
    assert!(round.reach() > 0.0 && round.core() > 0.0, "a round tip still previews its falloff");
}

#[test]
fn a_tip_swapped_mid_drag_does_not_copy_the_opacity_level_into_hardness() {
    let mut a = app(Tool::MixerBrush);
    let hard = a.session.tools.brush.hardness;
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    *a.session.tools.brush.tip = TipShape::Round;
    readout(&mut a, ToolEvent::Move { x: 125.0, y: 50.0, pressure: 1.0 });
    assert_eq!(a.session.tools.brush.hardness, hard, "a drag that began on a sampled tip never writes hardness");
    readout(&mut a, ToolEvent::Up { x: 125.0, y: 50.0 });
}

#[test]
fn a_tip_swapped_to_sampled_mid_drag_keeps_setting_hardness_not_opacity() {
    let mut a = app(Tool::MixerBrush);
    *a.session.tools.brush.tip = TipShape::Round;
    a.session.tools.brush.hardness = 0.5;
    let opacity = a.session.tools.brush.opacity;
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    *a.session.tools.brush.tip = chalk_tip();
    readout(&mut a, ToolEvent::Move { x: 100.0, y: 70.0, pressure: 1.0 });
    assert!(a.session.tools.brush.hardness > 0.5, "a drag that began on a round tip still takes the hardness");
    assert_eq!(a.session.tools.brush.opacity, opacity, "the hardness level is not copied into the opacity");
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 70.0 });
}

/// A drag that began on a sampled tip keeps its two rows, Diameter and Opacity, when the tip is swapped to a round one
/// mid-drag: the round-tip Opacity row is for a drag that began varying hardness (#19335 review).
#[test]
fn a_sampled_drag_keeps_two_rows_after_a_swap_to_a_round_tip() {
    let mut a = app(Tool::MixerBrush);
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    *a.session.tools.brush.tip = TipShape::Round;
    let rows = readout(&mut a, ToolEvent::Move { x: 110.0, y: 50.0, pressure: 1.0 });
    let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, ["Diameter:", "Opacity:"], "no repeated Opacity row");
    readout(&mut a, ToolEvent::Up { x: 110.0, y: 50.0 });
}

/// A drag that began on a round tip keeps its three rows, Diameter, Hardness and Opacity, when the tip is swapped to a
/// sampled one mid-drag (#19335 review).
#[test]
fn a_round_drag_keeps_three_rows_after_a_swap_to_a_sampled_tip() {
    let mut a = app(Tool::MixerBrush);
    *a.session.tools.brush.tip = TipShape::Round;
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    *a.session.tools.brush.tip = chalk_tip();
    let rows = readout(&mut a, ToolEvent::Move { x: 110.0, y: 50.0, pressure: 1.0 });
    let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels.len(), 3, "the rows of a round-tip gesture: {labels:?}");
    assert_eq!(labels[2], "Opacity:");
    readout(&mut a, ToolEvent::Up { x: 110.0, y: 50.0 });
}
