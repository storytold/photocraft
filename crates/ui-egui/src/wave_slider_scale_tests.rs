use craft::ui::patterns::form_dialogs::ParamKind;

#[test]
fn wave_sliders_reach_the_middle_of_their_range_halfway_along_the_track() {
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let command = "filter.distort.wave";
    let spec = photocraft_engine::commands::find(command).unwrap().params;
    let rows = crate::dialogs::filter_dialog::params(&mut app, command, spec);
    for key in ["generators", "wavelengthMin", "wavelengthMax", "amplitudeMin", "amplitudeMax"] {
        let row = rows.iter().find(|p| p.key == key).unwrap();
        let ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("no {key} slider") };
        let middle = scale.value_at(&(*min..=*max), 0.5);
        assert!((middle - (min + max) / 2.0).abs() < 1e-6, "{key} at halfway: {middle}");
    }
}
