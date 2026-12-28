//! A Shapes drop uses the pointer location, even when the new shape would cross an edge (#31959).

use craft::keymap::Mods;
use egui::vec2;
use serde_json::json;

use super::{Act, PresetEvent, PresetKey, SHAPES, canvas_drop_rect, panel_act};
use crate::PhotocraftApp;

#[test]
fn a_pasteboard_drop_picks_the_tool_and_an_inside_drop_places_the_shape() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    app.session.prefs.edit(|prefs| prefs.tools.overscroll = true);
    crate::canvas::testing::frame(&mut app);
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (1.0, [32.0, 24.0]);
    view.clear_pending();
    crate::canvas::testing::frame(&mut app);

    let center = canvas_drop_rect(&app).center();
    let drop_at = |x| PresetEvent::drop_at(PresetKey::Item("Heart".into()), center + vec2(x, 0.0), Mods::NONE);
    assert_eq!(panel_act(&app, SHAPES, &drop_at(-36.0)), Some(Act::CustomShapeTool));
    assert_eq!(panel_act(&app, SHAPES, &drop_at(canvas_drop_rect(&app).width())), Some(Act::CustomShapeTool));
    assert!(matches!(panel_act(&app, SHAPES, &drop_at(-30.0)), Some(Act::Run(cmd, _)) if cmd == "shape.presets.place"));

    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert_eq!(panel_act(&app, SHAPES, &drop_at(0.0)), None);
}
