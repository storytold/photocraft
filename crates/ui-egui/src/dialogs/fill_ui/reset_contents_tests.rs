//! #14642: Fill opens (and Alt+Reset returns) on the fill-from-surroundings entry, as the
//! reference application does. Where it can't fill (no selection, #17461, covered in
//! `no_selection_fallback_tests`; a mask, which the engine refuses) the dialog falls back to
//! Foreground Color for that open, so a plain OK still fills. Remembered choices after OK still win.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use super::*;
use crate::smart_filter_dialog::tests::{cancel, confirm, set};

/// A white 40×30 document with a pixel layer "Paint" (white, a small red patch in its middle) active, and a selection
/// around the patch when `selected`.
fn app(selected: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("edit.fill", json!({"contents": "white"})).unwrap();
    app.run("select.rect", json!({"x": 16, "y": 13, "width": 3, "height": 3})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    if selected {
        app.run("select.rect", json!({"x": 12, "y": 10, "width": 12, "height": 10})).unwrap();
    }
    app
}

fn contents(app: &PhotocraftApp, id: DialogId) -> String {
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("a hosted dialog");
    dialog.fields().text("contents").expect("a Contents value").to_string()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn layer_px(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

/// An 8-bit Multichannel document with ink channels and no layer: black on the left, white on the right, a selection
/// on the left region, and a mid-grey foreground.
fn inks_only_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.is_multichannel_inks_only(), "the conversion leaves only ink pixels");
    app.run("tools.setColors", json!({"foreground": "#808080"})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    app
}

/// The ink densities at one pixel, in channel order.
fn inks(app: &PhotocraftApp, x: i32, y: i32) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.surface.sample_channel(x, y, 0)).collect()
}

/// Alt+Reset in the open dialog, as the framework's Reset does: the dialog stays open.
fn reset(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.reset_by_id(&ctx, id), "Reset changes the values");
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "the dialog stays open");
}

#[test]
fn alt_reset_returns_to_content_aware_with_the_measured_options() {
    let mut app = app(true);
    let id = open(&mut app);
    set(&mut app, id, "colorAdaptation", json!(false));
    set(&mut app, id, "contents", json!("white"));
    set(&mut app, id, "mode", json!("multiply"));
    set(&mut app, id, "opacity", json!(40));
    set(&mut app, id, "preserveTransparency", json!(true));
    reset(&mut app, id);
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("a hosted dialog");
    let f = dialog.fields();
    assert_eq!(f.text("contents"), Some("contentAware"), "Alt+Reset sets the fill-from-surroundings entry");
    assert_eq!(f.bool("colorAdaptation"), Some(true));
    assert_eq!(f.text("mode"), Some("normal"));
    assert_eq!(f.number("opacity"), Some(100.0));
    assert_eq!(f.bool("preserveTransparency"), Some(false));
    cancel(&mut app, id);
}

#[test]
fn a_fresh_open_with_a_selection_fills_from_the_surroundings_on_plain_ok() {
    let mut app = app(true);
    let before = (history(&app), layer_px(&app, 17, 14));
    let id = open(&mut app);
    assert_eq!(contents(&app, id), "contentAware");
    confirm(&mut app, id);
    assert_eq!(history(&app), before.0 + 1, "plain OK fills");
    assert_ne!(layer_px(&app, 17, 14), before.1, "the red patch was filled from its white surroundings");
}

#[test]
fn a_fresh_open_without_a_selection_opens_on_foreground_and_fills() {
    let mut app = app(false);
    let id = open(&mut app);
    assert_eq!(contents(&app, id), "foreground");
    let before = history(&app);
    confirm(&mut app, id);
    assert_eq!(history(&app), before + 1, "plain OK fills");
    assert_eq!(layer_px(&app, 2, 2), [0.0, 0.0, 0.0, 1.0], "the whole layer took the foreground");
}

#[test]
fn on_a_layer_mask_the_default_is_foreground_and_content_aware_greyed() {
    let mut app = app(true);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.ui.mask_target = true;
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    let mask = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        photocraft_engine::channel_cmds::read_target_surface(&st.doc, st.active_layer, &json!({"target": "mask"})).unwrap().sample_channel(17, 14, 0)
    };
    let pixels = layer_px(&app, 17, 14);
    assert_eq!(mask(&app), 1.0);
    let id = open(&mut app);
    assert_eq!(contents(&app, id), "foreground");
    set(&mut app, id, "contents", json!("white"));
    reset(&mut app, id);
    assert_eq!(contents(&app, id), "foreground", "Alt+Reset on a mask");
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.set_json_field(&ctx, id, "contents", json!("contentAware")).is_err(), "greyed on a mask");
    let before = history(&app);
    confirm(&mut app, id);
    assert_eq!(history(&app), before + 1, "plain OK fills the mask");
    assert!(mask(&app) < 1.0, "the selected mask pixels took the foreground");
    assert_eq!(layer_px(&app, 17, 14), pixels, "the layer's own pixels are untouched");
}

#[test]
fn a_layerless_multichannel_selection_opens_on_foreground_and_fills() {
    let mut app = inks_only_app();
    let (inside, outside) = (inks(&app, 8, 8), inks(&app, 30, 20));
    let id = open(&mut app);
    assert_eq!(contents(&app, id), "foreground", "Content-Aware needs a layer, so Foreground is the supported default");
    let before = history(&app);
    confirm(&mut app, id);
    assert_eq!(history(&app), before + 1, "plain OK fills");
    assert_ne!(inks(&app, 8, 8), inside, "the selected ink region took the foreground");
    assert_eq!(inks(&app, 30, 20), outside, "outside the selection keeps its inks");
}

#[test]
fn a_multichannel_document_with_layer_pixels_still_defaults_to_content_aware() {
    let mut app = inks_only_app();
    {
        let st = app.session.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(st.doc_mut());
        let layer = doc.layers.first_mut().expect("the conversion keeps a Background row");
        layer.surface_mut().expect("a raster surface").write_pixel(0, 0, &[1.0; 4]);
        assert!(!doc.is_multichannel_inks_only(), "real layer pixels keep the layer path");
    }
    let id = open(&mut app);
    assert_eq!(contents(&app, id), "contentAware", "a real layer can fill from its surroundings");
}

#[test]
fn remembered_choices_still_win_over_the_default() {
    let mut app = app(true);
    let id = open(&mut app);
    set(&mut app, id, "contents", json!("white"));
    confirm(&mut app, id);
    let id = open(&mut app);
    assert_eq!(contents(&app, id), "white");
    cancel(&mut app, id);
}
