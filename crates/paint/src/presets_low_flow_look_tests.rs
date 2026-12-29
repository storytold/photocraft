//! #27094: the faint built-ins paint faintly and build up over a tool at 100 % flow, and leave
//! nothing behind for the next brush.

use super::{builtin_shared, find};
use crate::StrokePoint;
use crate::brush::BrushSettings;
use crate::render::render_stroke;
use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

const FAINT: [&str; 3] = ["Airbrush Soft", "Airbrush Pressure Flow", "Ink Wash Sponge"];

/// The mean alpha along the middle of a stroke after one pass and after a second one over it.
fn passes(brush: &BrushSettings, pressure: f32) -> (f32, f32) {
    let line = [StrokePoint::new(80.0, 150.0, pressure), StrokePoint::new(320.0, 150.0, pressure)];
    let mean = |s: &Surface| (170..230).flat_map(|x| (140..160).map(move |y| (x, y))).map(|(x, y)| s.rgba(x, y)[3]).sum::<f32>() / 1200.0;
    let mut s = Surface::new(PixelFormat::RGBA32F);
    render_stroke(&mut s, brush, &line, None, false, 1.0);
    let once = mean(&s);
    render_stroke(&mut s, brush, &line, None, false, 1.0);
    (once, mean(&s))
}

#[test]
fn faint_presets_paint_lighter_than_soft_round_and_build_up() {
    let presets = builtin_shared();
    let tool = BrushSettings::default();
    for name in FAINT {
        let picked = find(&presets, name).unwrap().picked_over(&tool);
        assert_eq!(picked.flow, tool.flow, "{name} leaves the tool's Flow alone");
        let round = find(&presets, "Soft Round").unwrap().picked_over(&BrushSettings { size: picked.size, ..tool.clone() });
        assert_eq!(round.size, picked.size);
        let ((once, twice), (solid, _)) = (passes(&picked, 1.0), passes(&round, 1.0));
        assert!(once > 0.02 && once < solid * 0.8, "{name}: one stroke {once}, Soft Round {solid}");
        assert!(twice > once * 1.1, "{name}: the second stroke {twice} builds up over {once}");
    }
}

/// The strength scales the tool's flow, so the options bar still makes a faint preset fainter.
#[test]
fn a_faint_preset_still_follows_the_tools_flow_and_the_pen() {
    let presets = builtin_shared();
    for name in FAINT {
        let preset = find(&presets, name).unwrap();
        let full = passes(&preset.picked_over(&BrushSettings::default()), 1.0).0;
        let half = passes(&preset.picked_over(&BrushSettings { flow: 0.5, ..Default::default() }), 1.0).0;
        assert!(half > 0.0 && half < full, "{name}: {half} at half flow, {full} at full flow");
    }
    let airbrush = find(&presets, "Airbrush Pressure Flow").unwrap().picked_over(&BrushSettings::default());
    assert!(passes(&airbrush, 0.3).0 < passes(&airbrush, 1.0).0, "light pressure paints lighter");
}

#[test]
fn soft_round_after_a_faint_preset_paints_as_before() {
    let presets = builtin_shared();
    let round = find(&presets, "Soft Round").unwrap();
    let tool = BrushSettings { size: 80.0, ..Default::default() };
    let before = round.picked_over(&tool);
    for name in FAINT {
        let mut after = round.picked_over(&find(&presets, name).unwrap().picked_over(&tool));
        // A plain round pick keeps the diameter, which the faint preset set.
        after.resize_with_dual_brush(before.size);
        assert_eq!(after, before, "{name}");
    }
}

/// A built-in's Flow is dropped by a pick, so none may rely on it.
#[test]
fn no_builtin_hides_its_look_in_a_flow_that_a_pick_drops() {
    for preset in builtin_shared().iter().filter(|p| !p.captures.tool_settings) {
        assert_eq!(preset.brush.flow, 1.0, "{}", preset.name);
    }
}
