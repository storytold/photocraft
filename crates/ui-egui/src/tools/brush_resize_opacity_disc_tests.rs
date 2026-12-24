//! #25341: while the vertical Alt+right-drag changes the opacity of a round tip, the HUD's disc at the press point is
//! solid out to its edge, whatever the hardness; while it changes the hardness, or the tip is sampled, the disc keeps
//! the falloff.

use super::*;

/// Coverage of the preview disc at 90 % of its radius for a 30 px radius and brush hardness 40 %.
fn near_edge(hardness_at_press: bool, sampled: bool) -> f32 {
    let radius = 30.0;
    let hardness = preview_hardness(hardness_at_press, sampled, 0.4);
    photocraft_paint::tip_falloff(radius * 0.9, radius, hardness)
}

#[test]
fn opacity_mode_disc_is_solid_to_the_edge() {
    assert!(near_edge(false, false) > 0.99, "coverage {}", near_edge(false, false));
}

#[test]
fn hardness_mode_disc_keeps_the_falloff() {
    assert!(near_edge(true, false) < 0.9, "coverage {}", near_edge(true, false));
    assert_eq!(preview_hardness(true, false, 0.4), 0.4);
}

#[test]
fn sampled_tip_disc_keeps_the_falloff() {
    assert_eq!(preview_hardness(false, true, 0.4), 0.4);
}
