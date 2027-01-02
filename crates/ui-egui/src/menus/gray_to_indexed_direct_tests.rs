//! #30431: Image › Mode › Indexed Color converts a flat Grayscale 8 document at once, without its dialog and without
//! dither; RGB 8, a layered gray document and a call with parameters keep today's behaviour.

use craft::ui::runtime::commands::{CommandRef, FirePhase, FireSource, Fired};
use photocraft_doc::ColorMode;
use serde_json::json;

use crate::PhotocraftApp;

fn app(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 8, "mode": mode, "depth": 8})).unwrap();
    app.session
        .edit("swatches", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            for x in 0..16 {
                let gray = if x < 8 { 0.2 } else { 0.7 };
                for y in 0..8 {
                    let px: &[f32] = if mode == "gray" { &[gray, 1.0] } else { &[gray, gray, gray, 1.0] };
                    surface.write_pixel(x, y, px);
                }
            }
            Ok(())
        })
        .unwrap();
    app
}

/// Lets a background job finish and its result land, as the frame loop does.
fn settle(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    // A busy test runner can take long; its own time limit catches a job that never ends.
    while app.session.has_jobs() {
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    crate::jobs_ui::tick(app, &ctx);
}

fn click(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let item = Fired::new(CommandRef::new("image.mode.indexedColor"), FireSource::Menu, FirePhase::Press, 0.0);
    crate::shortcut_dispatch::run_fired(app, &ctx, &[item]);
}

#[test]
fn a_flat_gray_document_converts_at_once_with_one_history_state_and_no_dither() {
    let mut app = app("gray");
    let past = app.session.active().unwrap().history.past_len();
    click(&mut app);
    assert!(!app.dialog_open(), "no dialog");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Indexed);
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.doc.color_table.as_ref().unwrap().colors.len(), 2, "each gray area stays one gray");
}

#[test]
fn rgb_still_opens_the_dialog() {
    let mut app = app("rgb");
    click(&mut app);
    assert!(app.dialog_open());
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Rgb);
}

#[test]
fn a_layered_gray_document_keeps_the_dialog() {
    let mut app = app("gray");
    app.run("layer.new.layer", json!({})).unwrap();
    click(&mut app);
    assert!(app.dialog_open());
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Grayscale);
}

#[test]
fn a_call_with_parameters_still_uses_them() {
    let mut app = app("gray");
    app.run("image.mode.indexedColor", json!({"palette": "uniform", "colors": 8, "dither": "none"})).unwrap();
    assert!(!app.dialog_open());
    assert_eq!(app.session.active().unwrap().doc.color_table.as_ref().unwrap().colors.len(), 8);
}

#[test]
fn a_refused_direct_conversion_opens_the_dialog_and_leaves_no_error() {
    // 256 distinct grays plus a clear pixel: Exact needs a free slot for the clear entry, so the engine refuses.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // With the default Dot Gain 20 gray some of the 256 grays share one RGB value; a gamma 2.2 working gray keeps all 256.
    app.run("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    app.run("file.new", json!({"width": 256, "height": 2, "mode": "gray", "depth": 8})).unwrap();
    app.session
        .edit("grays", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            for x in 0..256i32 {
                surface.write_pixel(x, 0, &[x as f32 / 255.0, 1.0]);
                surface.write_pixel(x, 1, &[0.5, 0.0]);
            }
            Ok(())
        })
        .unwrap();
    let past = app.session.active().unwrap().history.past_len();
    let direct = json!({"palette": "exact", "dither": "none", "forced": "none"});
    assert!(app.session.execute("image.mode.indexedColor", direct).is_err(), "premise: the engine refuses this document");
    click(&mut app);
    assert!(app.dialog_open(), "the dialog opens instead of an error");
    assert!(!app.ui.status_error, "no error in the status bar: {}", app.ui.status);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale);
    assert_eq!(st.history.past_len(), past);
}

#[test]
fn an_open_question_keeps_its_message_and_opens_no_dialog() {
    let mut app = app("gray");
    crate::dialogs::live_shape_prompt::open_for_test(&mut app);
    let question = crate::dialogs::live_shape_prompt::open_question(&app).expect("the question is open");
    let past = app.session.active().unwrap().history.past_len();
    click(&mut app);
    assert_eq!(crate::dialogs::live_shape_prompt::open_question(&app), Some(question), "the question is still the only dialog");
    assert!(app.ui.status_error, "the refusal is shown: {}", app.ui.status);
    assert_eq!(app.ui.status, "Answer the open question first.");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale);
    assert_eq!(st.history.past_len(), past);
}

#[test]
fn with_background_jobs_a_refused_direct_conversion_still_opens_the_dialog() {
    // The desktop app runs Indexed Color as a background job; the refusal must still reach the menu.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    app.run("file.new", json!({"width": 256, "height": 2, "mode": "gray", "depth": 8})).unwrap();
    app.session
        .edit("grays", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            for x in 0..256i32 {
                surface.write_pixel(x, 0, &[x as f32 / 255.0, 1.0]);
                surface.write_pixel(x, 1, &[0.5, 0.0]);
            }
            Ok(())
        })
        .unwrap();
    app.background_jobs = true;
    let past = app.session.active().unwrap().history.past_len();
    click(&mut app);
    settle(&mut app);
    assert!(app.dialog_open(), "the dialog opens instead of an error");
    assert!(!app.ui.status_error, "no error in the status bar: {}", app.ui.status);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale);
    assert_eq!(st.history.past_len(), past);
}

#[test]
fn with_background_jobs_a_flat_gray_document_still_converts_at_once() {
    let mut app = app("gray");
    app.background_jobs = true;
    click(&mut app);
    settle(&mut app);
    assert!(!app.dialog_open(), "no dialog");
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Indexed);
}
