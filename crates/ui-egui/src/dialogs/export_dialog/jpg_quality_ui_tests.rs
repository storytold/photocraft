//! #13722, the control: what the Export As dialog itself shows for JPG Quality. These tests drive
//! the dialog through egui_kittest and read the accessibility tree, so they pin the row a person
//! sees and an assistive technology reads: the slider's name, value and ends, the step 6 a JPG pick
//! brings up every time, a quality set in a cancelled session, the 1 to 7 span of JPG's row, and
//! the 1 to 100 row WebP keeps. The Low and High captions
//! under the ends are drawing only (the slider gives assistive technology its value), so the shared
//! dialog's own tests check them, not the tree here.

use super::*;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

type QualityHarness = Harness<'static, Box<PhotocraftApp>>;

/// An app with a 20 x 10 document; its exporter and writer accept everything. The Export
/// preferences are the shipped ones except that WebP is asked lossy, so its Quality row is drawn
/// (the shipped preference is lossless, where the dialog offers no Quality row for WebP at all).
fn quality_app() -> Box<PhotocraftApp> {
    let services =
        crate::Services { export: Some(Box::new(|_, _, _| Ok((Vec::new(), Vec::new())))), write: Some(Box::new(|_, _| Ok(()))), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    app.session.prefs.edit(|p| p.export.webp_lossless = false);
    app
}

/// The Export As dialog open, driven through its own frames.
fn quality_harness() -> QualityHarness {
    harness_for(quality_app())
}

/// The Export As dialog of `app` open, driven through its own frames.
fn harness_for(app: Box<PhotocraftApp>) -> QualityHarness {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    open(h.state_mut()).unwrap();
    h.run_steps(4);
    h
}

/// Picks the format named `label` in the dialog's Format list, as a person clicks it.
fn pick_format(h: &mut QualityHarness, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Format").click();
    h.run_steps(3);
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// The settings the open dialog holds.
fn shown(h: &QualityHarness) -> ExportOptions {
    h.state().framework.dialogs.get::<HostedExportAs>().expect("Export As is open").options().clone()
}

/// The Quality row's slider, as the accessibility tree holds it.
fn quality_slider(h: &QualityHarness) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::Slider)
        .find(|node| node.accesskit_node().label().as_deref() == Some("Quality"))
        .expect("the Quality slider is in the accessibility tree")
}

/// What the tree says about the Quality slider: the value it announces and the two ends of the
/// scale its row offers.
fn quality_tree(h: &QualityHarness) -> (Option<f64>, Option<f64>, Option<f64>) {
    let node = quality_slider(h).accesskit_node();
    (node.numeric_value(), node.min_numeric_value(), node.max_numeric_value())
}

/// Types `text` into the Quality row's number field and commits it with Enter.
fn type_quality(h: &mut QualityHarness, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Quality").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(Role::SpinButton, "Quality").type_text(text);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The encoder quality the open dialog's settings would write for the format it is on.
fn written_quality(h: &QualityHarness) -> Option<u8> {
    let options = shown(h);
    let s = settings(&settings_from(&options, PixelSize::new(20, 10)));
    if options.format == "webp" { s.webp_quality } else { s.jpeg_quality }
}

/// Each format's row has its own scale: JPG's spans the seven steps and a typed 40, past the top, does not
/// leave them; WebP's opens on its own preference, spans 1 to 100 and writes a typed 100. Picking JPG again
/// puts it back on 6.
#[test]
fn each_format_keeps_its_own_quality_scale_and_jpg_opens_on_six() {
    let mut h = quality_harness();
    pick_format(&mut h, "JPG");
    assert_eq!(quality_tree(&h), (Some(6.0), Some(1.0), Some(7.0)), "JPG opens on 6 of 1 to 7");
    type_quality(&mut h, "40");
    let held = shown(&h).quality;
    assert!((JPG_QUALITY_MIN..=JPG_QUALITY_MAX).contains(&held), "a typed 40 stays on the scale, held {held}");
    assert_eq!(written_quality(&h), Some(jpg_encoder_quality(held)), "and the file writes the step the row holds");
    pick_format(&mut h, "WebP");
    assert_eq!(quality_tree(&h), (Some(85.0), Some(1.0), Some(100.0)), "WebP opens on its preference of 1 to 100");
    type_quality(&mut h, "100");
    assert_eq!(written_quality(&h), Some(100), "WebP writes its own quality");
    pick_format(&mut h, "JPG");
    assert_eq!(quality_tree(&h).0, Some(6.0), "a second pick of JPG is on 6 again");
}

/// Settings remembered from an export before the 1..7 scale carry a percent: a JPG remembered at 43
/// opens on step 3, its nearest step, not on the top step the dialog's own clamp would give it. A remembered
/// step (1 to 7) is already on the scale and opens unchanged: 2 stays 2.
#[test]
fn a_remembered_percent_quality_opens_on_its_nearest_step() {
    for (remembered, opens_on) in [(43, 3), (2, 2)] {
        let app = quality_app();
        let mut last = ExportOptions::default();
        last.format = "jpg".into();
        last.quality = remembered;
        craft::ui::runtime::memory::set_saved_value(app.ctx(), &REMEMBER, Some(last));
        let h = harness_for(app);
        assert_eq!(shown(&h).format, "jpg", "the remembered format opens");
        assert_eq!(shown(&h).quality, opens_on, "a remembered {remembered} opens on step {opens_on}");
    }
}

/// A quality set in a session that ends without an export does not open the next one: JPG on 7,
/// Escape closes the dialog, and the reopened dialog picks JPG on 6 again.
#[test]
fn a_quality_set_in_a_cancelled_session_does_not_open_the_next_one() {
    let mut h = quality_harness();
    pick_format(&mut h, "JPG");
    type_quality(&mut h, "7");
    assert_eq!(shown(&h).quality, 7, "the session did hold 7 before it was cancelled");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().export_open.is_none(), "Escape closed the dialog");
    open(h.state_mut()).unwrap();
    h.run_steps(3);
    pick_format(&mut h, "JPG");
    assert_eq!(shown(&h).quality, 6, "the next session picks JPG on 6, not the 7 of the cancelled one");
    assert_eq!(quality_tree(&h).0, Some(6.0), "and the tree announces that 6");
}
