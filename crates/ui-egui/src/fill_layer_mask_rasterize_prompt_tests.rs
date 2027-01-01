//! #17751: a painting tool pressed on a fill layer that has a layer mask, with the fill (not the
//! mask) targeted, shows the fill rasterize prompt; Cancel changes nothing; OK rasterizes and
//! keeps the mask and opacity; the press does not paint. With the mask targeted the stroke paints
//! the mask. A fill without a mask still asks as before.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

/// A Solid Color fill layer over a white Background, with its default mask and 50 % opacity.
fn fill_with_mask() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Fill(_)) && layer.mask.is_some());
    assert!((layer.opacity - 0.5).abs() < 1e-6, "50 % opacity");
    assert!(app.ui.mask_target, "a new fill layer targets its mask");
    app
}

/// Target the fill content (⌘2 / Channels Composite), as the reference's content-targeted case.
fn target_fill_content(app: &mut PhotocraftApp) {
    app.run("channel.target.composite", json!({})).unwrap();
    assert!(!app.ui.mask_target, "the fill content is targeted");
    assert_eq!(crate::canvas::paint_target(app), json!("pixels"));
    assert!(!app.layer_mask_targeted());
}

/// A Solid Color fill with no layer mask (Panel Options off).
fn fill_without_mask() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    // Prefs, not the live UI field alone — and after file.new so a new doc does not restore defaults.
    app.ui.layers_settings.options.use_default_masks_on_fill_layers = false;
    crate::layers_panel_ui::persist_options(&mut app);
    app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Fill(_)) && layer.mask.is_none());
    assert!(!app.ui.mask_target);
    app
}

fn click(app: &mut PhotocraftApp, tool: Tool) {
    app.ui.tool = tool;
    tool_event(app, ToolEvent::Down { x: 30.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: 30.0, y: 20.0 }, Modifiers::NONE);
}

fn prompt(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    alerts::prompt_tagged::<Rasterize>(app)
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn active_content(app: &PhotocraftApp) -> &'static str {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().content.kind_name()
}

fn mask_level(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.pixel(x, y)[0]
}

fn opacity(app: &PhotocraftApp) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().opacity
}

fn has_mask(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_some()
}

/// Fill content targeted: any pixel-painting tool asks to rasterize; Cancel changes nothing.
#[test]
fn fill_with_mask_content_targeted_asks_to_rasterize() {
    for tool in [Tool::Pencil, Tool::MixerBrush, Tool::Brush] {
        let mut app = fill_with_mask();
        target_fill_content(&mut app);
        let before = (past(&app), app.session.active().unwrap().doc.clone());
        click(&mut app, tool);
        let id = prompt(&app).unwrap_or_else(|| panic!("{tool:?}: the prompt opens"));
        assert_eq!(alerts::prompt_tag::<Rasterize>(&app).map(|t| t.kind), Some(Kind::Fill), "{tool:?}");
        assert_eq!(past(&app), before.0, "{tool:?}: nothing until the answer");
        let ctx = app.ctx().clone();
        crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
        assert!(prompt(&app).is_none(), "{tool:?}");
        assert_eq!(past(&app), before.0, "{tool:?}: Cancel changes nothing");
        assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &before.1) || *app.session.active().unwrap().doc == *before.1);
        assert_eq!(active_content(&app), "Fill", "{tool:?}");
    }
}

/// OK rasterizes the fill, keeps its mask and opacity, and does not replay the press.
#[test]
fn ok_rasterizes_keeping_mask_and_opacity_without_painting() {
    let mut app = fill_with_mask();
    target_fill_content(&mut app);
    let before = past(&app);
    click(&mut app, Tool::Pencil);
    let id = prompt(&app).expect("the prompt");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(active_content(&app), "Pixel");
    assert!(has_mask(&app), "the mask remains");
    assert!((opacity(&app) - 0.5).abs() < 1e-6, "opacity stays 50 %");
    assert_eq!(past(&app), before + 1, "one rasterize step, no paint");
    assert_eq!(mask_level(&app, 30, 20), 1.0, "the press did not paint the mask");
}

/// The mask targeted (default after create, or Channels mask): the stroke paints the mask.
#[test]
fn mask_targeted_paints_the_mask_with_no_prompt() {
    for retarget in [false, true] {
        let mut app = fill_with_mask();
        if retarget {
            target_fill_content(&mut app);
            app.run("channel.target", json!({"channel": "mask"})).unwrap();
        }
        assert!(app.ui.mask_target, "retarget={retarget}");
        assert_eq!(crate::canvas::paint_target(&app), json!("mask"), "retarget={retarget}");
        assert!(app.layer_mask_targeted(), "retarget={retarget}");
        app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        let before = past(&app);
        click(&mut app, Tool::Pencil);
        assert!(prompt(&app).is_none(), "retarget={retarget}: no rasterize prompt");
        assert_eq!(past(&app), before + 1, "retarget={retarget}: the stroke paints");
        assert!(mask_level(&app, 30, 20) < 1.0, "retarget={retarget}: the mask is painted");
        assert_eq!(active_content(&app), "Fill", "retarget={retarget}: still a fill layer");
    }
}

/// A fill without a mask still asks, as before.
#[test]
fn fill_without_a_mask_still_asks() {
    let mut app = fill_without_mask();
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"));
    let before = past(&app);
    click(&mut app, Tool::Pencil);
    let id = prompt(&app).expect("the prompt");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(active_content(&app), "Pixel");
    assert_eq!(past(&app), before + 1);
}
