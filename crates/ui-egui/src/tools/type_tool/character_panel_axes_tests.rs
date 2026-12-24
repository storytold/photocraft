//! The Character controls' variable-font axes (#12658): they show the axis values a type layer stores, also after the
//! layer was moved and selected again, so the settings do not read as undone and an axis edit starts from them. Where
//! the selected layers differ on an axis, that axis is mixed and left out of the shared values.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const WGHT: [u8; 4] = *b"wght";
const WDTH: [u8; 4] = *b"wdth";

/// Axis values by tag, as the Character controls hold them.
type AxisValues = Vec<([u8; 4], f32)>;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A type layer whose text sets the axes `variations` (`{"wght": 650}`), made through the type command.
fn layer_with_axes(app: &mut PhotocraftApp, y: u32, variations: serde_json::Value) -> LayerId {
    let made = app.run("type.create", json!({"text": "Axes", "font": "Inter", "size": 24, "x": 40, "y": y, "variations": variations})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

fn select(app: &mut PhotocraftApp, id: LayerId, mode: &str) {
    app.run("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
}

/// The axis values the Character controls show, and the axes they show as mixed.
fn shown_axes(app: &PhotocraftApp) -> (AxisValues, Vec<[u8; 4]>) {
    let values = super::values::character_values(app);
    (values.axes.unwrap_or_default(), values.mixed_axes)
}

fn value_of(axes: &[([u8; 4], f32)], tag: [u8; 4]) -> Option<f32> {
    axes.iter().find(|(t, _)| *t == tag).map(|(_, v)| *v)
}

#[test]
fn the_axes_show_the_layers_stored_values_after_a_move_and_a_reselect() {
    let mut app = new_app();
    let styled = layer_with_axes(&mut app, 80, json!({"wght": 650, "wdth": 80}));
    let other = layer_with_axes(&mut app, 240, json!({}));
    select(&mut app, styled, "replace");
    let (axes, mixed) = shown_axes(&app);
    assert_eq!(value_of(&axes, WGHT), Some(650.0), "the stored weight axis shows: {axes:?}");
    assert_eq!(value_of(&axes, WDTH), Some(80.0), "the stored width axis shows: {axes:?}");
    assert!(mixed.is_empty(), "one layer mixes nothing: {mixed:?}");

    app.run("layer.translate", json!({"dx": 30, "dy": 12})).unwrap();
    select(&mut app, other, "replace");
    select(&mut app, styled, "replace");
    let (axes, _) = shown_axes(&app);
    assert_eq!(value_of(&axes, WGHT), Some(650.0), "moved and selected again, the weight axis still shows: {axes:?}");
    assert_eq!(value_of(&axes, WDTH), Some(80.0), "moved and selected again, the width axis still shows: {axes:?}");
}

#[test]
fn an_axis_the_selected_layers_set_differently_shows_mixed_and_the_shared_one_shows_its_value() {
    let mut app = new_app();
    let light = layer_with_axes(&mut app, 80, json!({"wght": 300, "wdth": 80}));
    let heavy = layer_with_axes(&mut app, 240, json!({"wght": 800, "wdth": 80}));
    select(&mut app, light, "replace");
    select(&mut app, heavy, "add");
    let (axes, mixed) = shown_axes(&app);
    assert!(mixed.contains(&WGHT), "the weights differ: {mixed:?}");
    assert_eq!(value_of(&axes, WGHT), None, "a mixed axis holds no shared value, so an edit of another axis leaves it: {axes:?}");
    assert_eq!(value_of(&axes, WDTH), Some(80.0), "both layers share the width: {axes:?}");
    assert!(!mixed.contains(&WDTH), "{mixed:?}");
}
