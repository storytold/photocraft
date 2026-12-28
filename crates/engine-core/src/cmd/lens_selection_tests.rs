use super::*;

#[test]
fn lens_correction_ignores_rectangular_and_feathered_selections_on_pixel_layers() {
    wide_angle_selection_tests::check_whole_layer(|s| {
        s.execute(LENS, json!({"distortion": -100})).unwrap();
    });
}

#[test]
fn fade_after_lens_correction_on_a_named_layer_fades_that_layer() {
    wide_angle_selection_tests::check_fade_named_layer(LENS, json!({"distortion": -100}));
}

#[test]
fn fade_in_a_blend_mode_after_lens_correction_ignores_the_selection_too() {
    wide_angle_selection_tests::check_fade_whole_layer(|s| {
        s.execute(LENS, json!({"distortion": -100})).unwrap();
    });
}
