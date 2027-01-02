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

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.5, "opacity": 1.0}})).unwrap();
    *app.session.tools.brush.tip = chalk_tip();
    app.ui.tool = Tool::MixerBrush;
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
fn mixer_sampled_vertical_drag_changes_nothing() {
    let mut a = app();
    let hard = a.session.tools.brush.hardness;
    let opacity = a.session.tools.brush.opacity;
    let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    assert_eq!(got, vec![("Diameter:".to_owned(), "40 px".to_owned()), ("Opacity:".to_owned(), "100%".to_owned())]);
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

/// A drag keeps the rows and the level it began with when the tip is swapped mid-drag (#19335 review): begun on a sampled
/// tip it never writes the hardness, begun on a round one it goes on setting it.
#[test]
fn a_tip_swapped_mid_drag_keeps_the_rows_and_the_level_of_the_press() {
    let labels = |rows: Vec<(String, String)>| rows.into_iter().map(|(label, _)| label).collect::<Vec<_>>();
    let mut a = app();
    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    *a.session.tools.brush.tip = TipShape::Round;
    let rows = readout(&mut a, ToolEvent::Move { x: 125.0, y: 50.0, pressure: 1.0 });
    assert_eq!(labels(rows), ["Diameter:", "Opacity:"], "sampled at the press: no repeated Opacity row");
    readout(&mut a, ToolEvent::Up { x: 125.0, y: 50.0 });
    assert_eq!(a.session.tools.brush.hardness, 0.5, "a drag that began on a sampled tip never writes hardness");

    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    *a.session.tools.brush.tip = chalk_tip();
    let rows = readout(&mut a, ToolEvent::Move { x: 100.0, y: 70.0, pressure: 1.0 });
    assert_eq!(labels(rows), ["Diameter:", "Hardness:", "Opacity:"], "round at the press: its three rows");
    assert!(a.session.tools.brush.hardness > 0.5, "a drag that began on a round tip still takes the hardness");
    assert_eq!(a.session.tools.brush.opacity, 1.0, "the hardness level is not copied into the opacity");
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 70.0 });
}
