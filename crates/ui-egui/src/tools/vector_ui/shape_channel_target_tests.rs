//! #33437: while the Quick Mask or an alpha channel is edited, a shape tool in Shape mode paints its shape there, as
//! one History step named after the tool and without a layer; back on the layers it draws shape layers again.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// Inside the ring's band and inside its hole, for the drag of [`drag`].
const BAND: [i32; 2] = [54, 100];
const HOLE: [i32; 2] = [100, 100];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.ui.presets_ui.custom_shape = "Ring".into();
    app.ui.tool = Tool::CustomShape;
    app
}

fn drag(app: &mut PhotocraftApp) {
    testing::press(app, [50.0, 50.0], Modifiers::NONE);
    testing::move_to(app, [150.0, 150.0], Modifiers::NONE);
    testing::release(app, [150.0, 150.0], Modifiers::NONE);
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

fn state(app: &PhotocraftApp) -> &photocraft_engine::DocState {
    app.session.active().unwrap()
}

#[test]
fn a_drag_in_quick_mask_paints_the_mask_and_leaves_the_layers() {
    let mut app = app();
    app.run("tools.setColors", json!({"foreground": [0, 0, 0], "background": [1, 1, 1]})).unwrap();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    let (layers, steps) = (state(&app).doc.layers.len(), state(&app).history.past_len());
    drag(&mut app);
    let masked = |app: &PhotocraftApp| [BAND, HOLE].map(|[x, y]| state(app).doc.quick_mask.as_ref().unwrap().surface.sample_channel(x, y, 0));
    assert_eq!(masked(&app), [0.0, 1.0], "the shape is painted, its hole is not");
    assert_eq!((state(&app).doc.layers.len(), state(&app).history.past_len()), (layers, steps + 1));
    assert_eq!(state(&app).history.undo_label(), Some("Custom Shape Tool"));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(masked(&app), [1.0, 1.0]);
    app.run("edit.redo", json!({})).unwrap();

    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    let selection = state(&app).doc.selection.as_ref().expect("the mask is a selection now");
    assert_eq!([BAND, HOLE].map(|[x, y]| selection.sample_channel(x, y, 0)), [0.0, 1.0]);
    drag(&mut app);
    assert_eq!(state(&app).doc.layers.len(), layers + 1, "a shape layer again");
}

#[test]
fn a_drag_with_an_alpha_channel_targeted_paints_the_grey_of_the_foreground() {
    let mut app = app();
    app.run("channel.new", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": [1, 0, 0], "background": [0, 0, 0]})).unwrap();
    let layers = state(&app).doc.layers.len();
    drag(&mut app);
    let level = |[x, y]: [i32; 2]| state(&app).doc.channels[0].surface.sample_channel(x, y, 0);
    assert_eq!(level(HOLE), 0.0);
    assert!(level(BAND) > 0.0 && level(BAND) < 0.5, "red is a dark grey, not white: {}", level(BAND));
    assert_eq!(state(&app).doc.layers.len(), layers);
}
