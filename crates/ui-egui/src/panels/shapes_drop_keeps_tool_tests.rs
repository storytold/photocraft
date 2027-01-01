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

/// A drop of `shape` at `offset` points from the canvas' centre, in a pass the UI runtime's hooks run for, so the
/// canvas can take tool events after it.
fn drop_shape_on(app: &mut PhotocraftApp, shape: &str, offset: f32) {
    let at = canvas_drop_rect(app).center() + vec2(offset, 0.0);
    let ctx = app.ctx().clone();
    let event = PresetEvent::drop_at(PresetKey::Item(shape.into()), at, Mods::NONE);
    ctx.run_ui(egui::RawInput::default(), |ui| apply(app, ui.ctx(), SHAPES, &[], &[], vec![event.clone()])).textures_delta.clear();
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

/// The shape a drop beside the document stored is the one the Custom Shape tool draws next. The Ring is dropped, not
/// the Heart the tool draws when no shape was picked, and drawn in Path mode so the work path can be compared.
#[test]
fn the_custom_shape_tool_draws_the_shape_dropped_beside_the_document() {
    let mut app = app();
    crate::tool_memory::select(&mut app, Tool::Move);
    drop_shape_on(&mut app, "Ring", -36.0);
    assert_eq!(app.ui.tool, Tool::Move);

    crate::tool_memory::select(&mut app, Tool::CustomShape);
    app.ui.tool_options.shape_mode = craft::draw::ui::VectorMode::Path;
    let none = egui::Modifiers::NONE;
    use crate::canvas::{ToolEvent, tool_event};
    tool_event(&mut app, ToolEvent::Down { x: 8.0, y: 4.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Move { x: 48.0, y: 44.0, pressure: 1.0 }, none);
    tool_event(&mut app, ToolEvent::Up { x: 48.0, y: 44.0 }, none);
    assert!(!app.ui.status_error, "{}", app.ui.status);

    let work = app.session.active().unwrap().doc.work_path.clone().expect("the drag drew a work path");
    let shape = |name: &str| {
        let preset = photocraft_engine::presets::shapes::builtin().into_iter().flat_map(|g| g.items).find(|p| p.name == name).unwrap();
        photocraft_engine::presets::shapes::fit(&preset.path, [8.0, 4.0, 40.0, 40.0], false)
    };
    let rect = photocraft_geom::Rect::from_xywh(0, 0, 64, 48);
    let differing = |want: &photocraft_doc::vector::Path| {
        let (a, b) = (photocraft_vector::path_coverage(&work, rect), photocraft_vector::path_coverage(want, rect));
        a.iter().zip(&b).filter(|(a, b)| (*a - *b).abs() > 0.5).count()
    };
    assert_eq!(differing(&shape("Ring")), 0, "the tool draws the dropped Ring");
    assert!(differing(&shape("Heart")) > 0, "not the Heart it draws without a pick");
}
