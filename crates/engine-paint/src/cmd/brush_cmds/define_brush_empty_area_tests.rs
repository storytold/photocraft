use super::*;

#[test]
fn defining_from_an_empty_area_reports_the_plain_error_without_creating_a_preset() {
    for background in ["white", "transparent"] {
        let mut session = crate::session();
        session.execute("file.new", json!({"width": 16, "height": 16, "background": background})).unwrap();
        session.execute("select.rect", json!({"x": 2, "y": 3, "width": 9, "height": 7})).unwrap();
        let presets = session.tools.presets.len();

        let error = session.execute("brush.defineFromSelection", json!({"name": "Empty tip"})).unwrap_err();

        assert_eq!(error.to_string(), "Could not complete the command because the selected area is empty.");
        assert_eq!(session.tools.presets.len(), presets);
    }
}

#[test]
fn an_empty_import_tip_retains_the_shared_sampler_error() {
    let error = sampled_brush("brush.presets.importImage", &[0.0; 4], 2, 2).unwrap_err();

    assert_eq!(error, bad("brush.presets.importImage", "the pixels contain no paint (all white or transparent)"));
}
