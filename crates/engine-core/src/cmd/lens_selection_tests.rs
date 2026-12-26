use super::*;

#[test]
fn lens_correction_ignores_rectangular_and_feathered_selections_on_pixel_layers() {
    wide_angle_selection_tests::check_whole_layer(|s| {
        s.execute(LENS, json!({"distortion": -100})).unwrap();
    });
}
