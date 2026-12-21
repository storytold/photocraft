//! #13738: Export As's Scale takes decimals and stops at 7500 % of the source. The dialog's own
//! field (the preset list, the limits and the rounding warning) is the shared Export As dialog's and
//! is tested there; these tests pin what the app does with the larger range: recorded steps,
//! remembered settings and saved presets.

use super::*;
use craft::ui::runtime::memory::set_saved_value;
use egui_kittest::Harness;

#[test]
fn a_recorded_scale_takes_decimals_up_to_7500_percent() {
    assert!(valid_setting("scale", &json!(7500)) && valid_setting("scale", &json!(33.3)));
    assert!(!valid_setting("scale", &json!(7501)) && !valid_setting("scale", &json!(0.5)));
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    let err = replay(&mut app, &json!({"path": "/x.png", "format": "png", "scale": 7600})).unwrap_err();
    assert!(err.contains("scale"), "{err}");
    let f = json!({"scale": 2500.5}).as_object().unwrap().clone();
    assert_eq!(options_of(&f).size, DialogSize::Scale(2500.5), "a recorded step past the earlier 1000 % keeps its scale");
}

/// The Export As dialog over a 200 × 150 document, opened after `remembered` was stored as its
/// last-used settings; the scale it opens with.
fn opened_scale(remembered: ExportOptions) -> DialogSize {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    set_saved_value(app.ctx(), &REMEMBER, Some(remembered));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    open(h.state_mut()).unwrap();
    h.run_steps(4);
    h.state().framework.dialogs.get::<HostedExportAs>().expect("Export As is open").options().size
}

#[test]
fn a_remembered_scale_up_to_7500_percent_opens_as_it_was() {
    for scale in [33.3, 7500.0] {
        let mut remembered = ExportOptions::default();
        remembered.size = DialogSize::Scale(scale);
        assert_eq!(opened_scale(remembered), DialogSize::Scale(scale));
    }
}

/// A saved preset holds its scale to the preset list's 1..=1000 %, which every build's list accepts:
/// the engine refuses a larger one, so the save would fail.
#[test]
fn a_preset_past_1000_percent_saves_held_to_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    let mut options = ExportOptions::default();
    options.size = DialogSize::Scale(2500.0);
    let stored = preset_settings(&options, PixelSize::new(200, 150));
    assert!(n(&stored, "scale", 0.0) <= 1000.0, "{stored:?}");
    app.run("file.export.presets.save", json!({"name": "Large", "settings": stored})).expect("the preset list takes it");
}
