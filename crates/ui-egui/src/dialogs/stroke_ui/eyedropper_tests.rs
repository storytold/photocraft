//! #26650: a canvas pick changes the colour Stroke applies without changing its swatch.

use craft::color_ui::ui::SampleSize;
use craft::theme::Srgba;
use craft::ui::runtime::requests::ColorRequest;
use egui::Modifiers;

use super::color_source_tests::{app, fields};
use super::*;
use crate::canvas::testing;
use crate::color_picker_ui;
use crate::dialogs::canvas_input::shown_tool;
use crate::dialogs::testing::{cancel, confirm};
use crate::smart_filter_dialog::tests::set;
use crate::state::Tool;

/// A black rectangle on white, Foreground red. Stroke its inside edge.
fn opened() -> (Box<PhotocraftApp>, DialogId) {
    let mut app = app();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    let id = open(&mut app);
    set(&mut app, id, "location", json!("inside"));
    set(&mut app, id, "width", json!(2));
    (app, id)
}

fn picker(app: &mut PhotocraftApp, id: DialogId) -> DialogId {
    let swatch = fields(app, id).color("color").unwrap();
    color_picker_ui::open_for_request(app, id, ColorRequest::new("color", Srgba::from_rgb_array(swatch)))
}

fn click_white(app: &mut PhotocraftApp) {
    let at = [5.5, 10.5];
    testing::clear_of_dialogs(app, at);
    testing::click(app, at, Modifiers::NONE);
}

fn edge(app: &PhotocraftApp) -> [f32; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(12, 15)
}

fn foreground(app: &PhotocraftApp) -> String {
    let [r, g, b, _] = app.session.tools.foreground;
    color_picker_ui::hex([r, g, b])
}

#[test]
fn a_click_overrides_an_earlier_picker_choice_and_survives_picker_cancel() {
    let (mut app, id) = opened();
    assert_eq!(shown_tool(&app), Tool::Eyedropper);
    assert!(crate::panels::info::hint(&app).is_some());
    let child = picker(&mut app, id);
    color_picker_ui::testing::set_color(&mut app, child, "#00ff00");
    confirm(&mut app, child).unwrap();
    let revision = app.session.active().unwrap().revision;
    click_white(&mut app);
    assert_eq!(app.framework.dialogs.stack().top(), Some(id));
    assert_eq!(app.session.active().unwrap().revision, revision, "the Brush did not paint");
    assert_eq!(foreground(&app), "#ffffff");
    assert_eq!(fields(&app, id).color("color"), Some([0., 1., 0.]));

    let child = picker(&mut app, id);
    assert_eq!(color_picker_ui::testing::current(&app, child).unwrap().color.to_rgb_array(), [0., 1., 0.]);
    color_picker_ui::testing::set_color(&mut app, child, "#0000ff");
    cancel(&mut app, child).unwrap();
    confirm(&mut app, id).unwrap();
    assert_eq!(edge(&app), [1.0; 4]);
    assert_eq!(foreground(&app), "#ffffff");
    assert_eq!(shown_tool(&app), Tool::Brush);
    assert!(crate::panels::info::hint(&app).is_none());
}

#[test]
fn a_later_picker_choice_wins_on_ok() {
    let (mut app, id) = opened();
    click_white(&mut app);
    let child = picker(&mut app, id);
    color_picker_ui::testing::set_color(&mut app, child, "#0000ff");
    confirm(&mut app, child).unwrap();
    confirm(&mut app, id).unwrap();
    assert_eq!(edge(&app), [0., 0., 1., 1.]);
    assert_eq!(app.session.tools.foreground, edge(&app));
}

#[test]
fn the_latest_sample_uses_the_eyedropper_size_and_alt_leaves_it_alone() {
    let (mut app, id) = opened();
    let at = [11.5, 15.5];
    testing::clear_of_dialogs(&mut app, at);
    testing::click(&mut app, at, Modifiers::NONE);
    assert_eq!(foreground(&app), "#ffffff");
    app.ui.tool_options.eyedropper.size = SampleSize::Avg5;
    testing::click(&mut app, at, Modifiers::NONE);
    let average = app.session.tools.foreground[0];
    assert!(average > 0.0 && average < 1.0, "the average includes the black rectangle");
    testing::clear_of_dialogs(&mut app, [5.5, 10.5]);
    testing::click(&mut app, [5.5, 10.5], Modifiers::ALT);
    assert_eq!(app.session.tools.foreground[0], average);
    confirm(&mut app, id).unwrap();
    assert!((edge(&app)[0] - average).abs() < 1.5 / 255.0);
}

#[test]
fn cancel_restores_the_tool_and_drops_the_override_but_keeps_foreground() {
    let (mut app, id) = opened();
    click_white(&mut app);
    cancel(&mut app, id).unwrap();
    assert_eq!(shown_tool(&app), Tool::Brush);
    assert_eq!(edge(&app), [0., 0., 0., 1.]);
    assert_eq!(foreground(&app), "#ffffff");

    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    let id = open(&mut app);
    set(&mut app, id, "location", json!("inside"));
    set(&mut app, id, "width", json!(2));
    confirm(&mut app, id).unwrap();
    assert_eq!(edge(&app), [1., 0., 0., 1.]);
}
