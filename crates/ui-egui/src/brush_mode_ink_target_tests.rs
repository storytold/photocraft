//! #28471: the Brush's Mode list with an ink or a spot channel as the target greys the modes that
//! need colour or transparency.

use serde_json::json;

use super::{Item, PaintModes, blend_items, choices, enabled};
use crate::PhotocraftApp;
use crate::state::Tool;

const GREYED: [&str; 8] = ["Behind", "Clear", "Darker Color", "Lighter Color", "Hue", "Saturation", "Color", "Luminosity"];

/// The Brush on a pixel layer of an RGB document.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app
}

/// The rows greyed in the canvas menu and in the options bar, in the order of each list.
fn greyed(app: &PhotocraftApp) -> [Vec<&'static str>; 2] {
    let menu = blend_items(true, true).into_iter().filter(|item| *item != Item::Separator && !enabled(app, *item)).filter_map(Item::label).collect();
    let disabled = PaintModes::of(app).disabled;
    [menu, choices().into_iter().filter(|(choice, _)| disabled.contains(choice)).map(|(_, label)| label).collect()]
}

fn assert_greyed(app: &PhotocraftApp, what: &str) {
    for mut rows in greyed(app) {
        rows.sort_unstable();
        let mut expected = GREYED;
        expected.sort_unstable();
        assert_eq!(rows, expected, "{what}");
    }
}

#[test]
fn inks_and_a_spot_channel_grey_eight_rows() {
    let mut multichannel = app();
    multichannel.run("image.mode.multichannel", json!({})).unwrap();
    multichannel.run("channel.target.composite", json!({})).unwrap();
    assert_greyed(&multichannel, "every ink");
    multichannel.run("channel.target", json!({"channel": 0})).unwrap();
    assert_greyed(&multichannel, "one ink");

    let mut spot = app();
    let before = greyed(&spot);
    spot.run("channel.newSpot", json!({"color": "#ff0000"})).unwrap();
    spot.run("channel.target", json!({"channel": 0})).unwrap();
    assert_greyed(&spot, "a spot channel");
    spot.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(greyed(&spot), before, "back on the composite");
}

#[test]
fn an_ordinary_alpha_channel_keeps_its_rows() {
    let mut app = app();
    app.run("channel.new", json!({})).unwrap();
    assert!(greyed(&app).iter().all(|rows| !rows.contains(&"Hue")), "{:?}", greyed(&app));
}
