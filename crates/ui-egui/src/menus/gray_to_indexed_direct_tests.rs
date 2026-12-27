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
