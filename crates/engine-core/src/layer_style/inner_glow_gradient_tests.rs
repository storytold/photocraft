//! Inner Glow's gradient (#14921): Method, "Color to Transparent" stored as the colour, and the PSD
//! and `.pcraft` round trips. The cases are shared with the outer glow: `glow_gradient_cases`.

use super::glow_gradient_cases as cases;

const KIND: &str = "innerGlow";

#[test]
fn inner_glow_takes_method_and_keeps_it() {
    cases::takes_method_and_keeps_it(KIND);
}

#[test]
fn color_to_transparent_is_stored_as_the_colour() {
    cases::color_to_transparent_is_stored_as_the_colour(KIND);
}

#[test]
fn black_to_white_stays_a_gradient() {
    cases::black_to_white_stays_a_gradient(KIND);
}

#[test]
fn a_method_without_stops_on_a_colour_glow_is_ignored() {
    cases::a_method_without_stops_on_a_colour_glow_is_ignored(KIND);
}

#[test]
fn bad_method_or_midpoints_are_refused_and_change_nothing() {
    cases::bad_method_or_midpoints_are_refused_and_change_nothing(KIND);
}

#[test]
fn gradient_and_method_survive_psd() {
    cases::gradient_and_method_survive_psd(KIND);
}

#[test]
fn gradient_and_method_survive_pcraft() {
    cases::gradient_and_method_survive_pcraft(KIND);
}

#[test]
fn an_old_pcraft_glow_without_the_field_loads() {
    cases::an_old_pcraft_glow_without_the_field_loads(KIND);
}

#[test]
fn a_method_glow_is_drawn_at_every_depth() {
    cases::a_method_glow_is_drawn_at_every_depth(KIND);
}

#[test]
fn a_colour_next_to_interpolation_keys_puts_the_colour_back() {
    cases::a_colour_next_to_interpolation_keys_puts_the_colour_back(KIND);
}

#[test]
fn custom_brings_the_recorded_transparency_back() {
    cases::custom_brings_the_recorded_transparency_back(KIND);
}

#[test]
fn a_recorded_midpoint_keeps_a_fade_a_gradient() {
    cases::a_recorded_midpoint_keeps_a_fade_a_gradient(KIND);
}

#[test]
fn a_malformed_midpoints_next_to_a_colour_is_refused() {
    cases::a_malformed_midpoints_next_to_a_colour_is_refused(KIND);
}

#[test]
fn custom_keeps_a_transparency_curve_with_a_moved_midpoint() {
    cases::custom_keeps_a_transparency_curve_with_a_moved_midpoint(KIND);
}

#[test]
fn new_transparency_stops_drop_the_recorded_transparency_midpoints() {
    cases::new_transparency_stops_drop_the_recorded_transparency_midpoints(KIND);
}

#[test]
fn an_unparsable_colour_next_to_a_method_changes_nothing() {
    cases::an_unparsable_colour_next_to_a_method_changes_nothing(KIND);
}
