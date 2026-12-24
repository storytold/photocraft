//! #25069: the Brush Preset picker's Size slider spreads sizes as the reference application measures them, the same
//! curve as the Brushes panel's: about 100 px at the middle of the track, 2 px per percent up to there, steep after.

use egui::accesskit::Role;
use egui::vec2;

use super::rig::{Rig, bar, canvas, click_at, open_chip, rect_of};
use crate::brush_panel::brushes::{size_at_track, size_track_position};
use crate::state::Tool;
use photocraft_engine::paint::MAX_BRUSH_SIZE;

/// The size a click at `t` of the picker's Size slider leaves.
fn click_track(h: &mut Rig, t: f32) -> f32 {
    let slider = rect_of(h, Role::Slider, "Size").expect("the picker's Size slider");
    click_at(h, slider.left_center() + vec2(slider.width() * t, 0.0));
    h.state().session.tools.brush.size
}

/// The picker's measured points (track fraction, pixels): 2 px per percent up to 100 px at mid-track, steep after.
#[test]
fn the_shared_track_goes_through_the_pickers_measured_points() {
    let max = f64::from(MAX_BRUSH_SIZE);
    for (t, size) in
        [(0.1, 20.0), (0.25, 50.0), (0.4, 80.0), (0.5, 100.0), (0.6, 136.0), (0.75, 196.0), (0.8, 275.0), (0.9, 480.0), (0.95, 2165.0), (1.0, 5000.0)]
    {
        let at = size_at_track(t, 1.0, max);
        let tolerance = if size < 200.0 { 4.0 } else { size * 0.02 };
        assert!((at - size).abs() <= tolerance, "{t}: {at} px, measured {size} px");
        assert!((size_track_position(at, 1.0, max) - t).abs() < 1e-6, "{t}: a typed size sits on the same curve");
    }
}

#[test]
fn clicks_on_the_canvas_pickers_size_track_follow_that_track() {
    // The middle of the slider, where the handle's inset does not move the fraction, and a quarter in.
    for (t, size) in [(0.5, 100.0), (0.25, 50.0)] {
        let mut h = canvas(Tool::Brush);
        let got = click_track(&mut h, t);
        assert!((got - size).abs() <= size * 0.1, "{t}: {got} px, measured {size} px (a log track gives about 71 at the middle)");
    }
}

#[test]
fn the_options_bar_picker_has_the_same_track_as_the_canvas_picker() {
    let mut on_canvas = canvas(Tool::Brush);
    let canvas_mid = click_track(&mut on_canvas, 0.5);
    let mut in_bar = bar(Tool::Brush);
    open_chip(&mut in_bar);
    let bar_mid = click_track(&mut in_bar, 0.5);
    assert!((canvas_mid - bar_mid).abs() <= 4.0, "canvas {canvas_mid} px, options bar {bar_mid} px");
    assert!((bar_mid - 100.0).abs() <= 10.0, "the middle of the bar picker's track is about 100 px: {bar_mid}");
}

#[test]
fn the_track_still_reaches_both_ends() {
    for (t, want) in [(0.0, 1.0), (1.0, 5000.0)] {
        let mut h = canvas(Tool::Brush);
        let slider = rect_of(&h, Role::Slider, "Size").expect("the picker's Size slider");
        // Inside the slider at its very ends, which the handle's inset clamps to the track's ends.
        let x = if t == 0.0 { slider.left() + 1.0 } else { slider.right() - 1.0 };
        click_at(&mut h, egui::pos2(x, slider.center().y));
        let got = h.state().session.tools.brush.size;
        assert_eq!(got, want, "{t}");
    }
}
