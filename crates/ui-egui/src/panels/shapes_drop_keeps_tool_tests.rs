//! A Shapes drop beside the document only stores the shape; the active tool stays (#35213).

use craft::keymap::Mods;
use egui::vec2;
use serde_json::json;

use super::{PresetEvent, PresetKey, SHAPES, apply, canvas_drop_rect};
use crate::PhotocraftApp;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    app.session.prefs.edit(|prefs| prefs.tools.overscroll = true);
    crate::canvas::testing::frame(&mut app);
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [32.0, 24.0]);
    view.clear_pending();
    crate::canvas::testing::frame(&mut app);
    app
}

fn drop_on(app: &mut PhotocraftApp, offset: f32) {
    let at = canvas_drop_rect(app).center() + vec2(offset, 0.0);
    let ctx = app.ctx().clone();
    ctx.begin_pass(egui::RawInput::default());
    let event = PresetEvent::drop_at(PresetKey::Item("Heart".into()), at, Mods::NONE);
    apply(app, &ctx, SHAPES, &[], &[], vec![event]);
    ctx.end_pass().textures_delta.clear();
}

#[test]
fn a_pasteboard_drop_keeps_the_tool_and_stores_the_shape() {
    let mut app = app();
    crate::tool_memory::select(&mut app, Tool::Move);
    let layers = app.session.active().unwrap().doc.layers.len();
    drop_on(&mut app, -36.0);
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(app.ui.presets_ui.custom_shape, "Heart");
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers);
}

#[test]
fn a_drop_on_the_document_still_places_a_layer_and_keeps_the_tool() {
    let mut app = app();
    crate::tool_memory::select(&mut app, Tool::Move);
    let layers = app.session.active().unwrap().doc.layers.len();
    drop_on(&mut app, -30.0);
    assert_eq!(app.ui.tool, Tool::Move);
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers + 1);
}

#[test]
fn a_click_on_a_shape_still_selects_the_custom_shape_tool() {
    let mut app = app();
    crate::tool_memory::select(&mut app, Tool::Move);
    let ctx = app.ctx().clone();
    ctx.begin_pass(egui::RawInput::default());
    apply(&mut app, &ctx, SHAPES, &[], &[], vec![PresetEvent::select(PresetKey::Item("Heart".into()), Mods::NONE)]);
    ctx.end_pass().textures_delta.clear();
    assert_eq!(app.ui.tool, Tool::CustomShape);
}
