//! #29355: while Stroke Path (or Stroke Subpath) is open, the Eyedropper shows as current and a
//! click on the picture without modifiers picks the Foreground colour without closing the dialog.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::canvas_input::shown_tool;
use crate::dialogs::testing::{cancel, confirm};
use crate::state::Tool;

/// 120 × 60 transparent layer with red on the left half, blue on the right half, Foreground green,
/// active Brush tool (12 px hard tip), and a two-subpath saved path "Path 1" across the bottom.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 120, "height": 60, "background": "transparent"})).unwrap();
    for (x, color) in [(0, "#ff0000"), (60, "#0000ff")] {
        app.run("select.rect", json!({"x": x, "y": 0, "width": 60, "height": 25})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    crate::tool_memory::select(&mut app, Tool::Brush);
    app.run("tools.setBrush", json!({"brush": {"size": 12.0, "hardness": 100.0}})).unwrap();
    let line = |y: i32| json!({"closed": false, "knots": [[20, y], [100, y]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [line(38), line(50)]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app
}

fn foreground(app: &PhotocraftApp) -> [f32; 3] {
    let [r, g, b, _] = app.session.tools.foreground;
    [r, g, b]
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5 / 255.0)
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::clear_of_dialogs(app, at);
    testing::click(app, at, mods);
}

fn is_open(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.stack().top() == Some(id)
}

#[test]
fn stroke_path_click_picks_foreground_keeps_dialog_values_and_ok_strokes_with_it() {
    let mut app = app();
    super::open_target(&mut app, "path.stroke", "Path 1", true);
    let id = app.framework.dialogs.stack().top().expect("Stroke Path is open");
    {
        let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap();
        dialog.set_field("tool", "brush".into());
        dialog.set_field("simulatePressure", FieldValue::Bool(true));
    }
    assert_eq!(shown_tool(&app), Tool::Eyedropper, "the Eyedropper shows as current while Stroke Path is open");
    let revision = app.session.active().unwrap().revision;

    // Click on red: sets Foreground to red, keeps dialog open with its Tool and Simulate Pressure, edits nothing.
    click(&mut app, [15.5, 10.5], Modifiers::NONE);
    assert!(near(foreground(&app), [1.0, 0.0, 0.0]), "click picks red: {:?}", foreground(&app));
    assert!(is_open(&app, id), "Stroke Path must stay open after picking");
    assert_eq!(app.session.active().unwrap().revision, revision, "clicking must not paint or commit");
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone();
    assert_eq!(fields.text("tool"), Some("brush"));
    assert_eq!(fields.bool("simulatePressure"), Some(true));

    let blue = [90.5, 10.5];
    testing::clear_of_dialogs(&mut app, blue);
    for mods in [Modifiers::ALT, Modifiers::SHIFT, Modifiers::CTRL, Modifiers::MAC_CMD] {
        testing::press(&mut app, blue, mods);
        assert_eq!(shown_tool(&app), Tool::Eyedropper, "the Eyedropper still shows while {mods:?} is held");
        testing::release(&mut app, blue, mods);
        assert!(near(foreground(&app), [1.0, 0.0, 0.0]), "click with {mods:?} must leave Foreground untouched: {:?}", foreground(&app));
    }

    // OK strokes the path with the picked red color and restores Brush in the toolbar/options bar.
    confirm(&mut app, id).unwrap();
    assert_eq!(shown_tool(&app), Tool::Brush, "previous tool shows again after OK");
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let px = layer.rgba(60, 38);
    assert!(near([px[0], px[1], px[2]], [1.0, 0.0, 0.0]), "OK must stroke path with picked red: {px:?}");
}

#[test]
fn stroke_path_drag_from_the_picture_leaves_foreground_alone() {
    let mut app = app();
    super::open_target(&mut app, "path.stroke", "Path 1", true);
    let id = app.framework.dialogs.stack().top().expect("Stroke Path is open");
    let revision = app.session.active().unwrap().revision;
    let (red, blue) = ([15.5, 10.5], [90.5, 10.5]);
    testing::clear_of_dialogs(&mut app, red);

    // A drag from red to blue, released on blue or back on the press point, picks nothing.
    for end in [blue, red] {
        testing::press(&mut app, red, Modifiers::NONE);
        testing::move_to(&mut app, [50.5, 10.5], Modifiers::NONE);
        testing::move_to(&mut app, end, Modifiers::NONE);
        testing::release(&mut app, end, Modifiers::NONE);
        assert!(near(foreground(&app), [0.0, 1.0, 0.0]), "a drag ending at {end:?} must leave Foreground green: {:?}", foreground(&app));
    }
    assert!(is_open(&app, id), "Stroke Path must stay open after a drag");
    assert_eq!(app.session.active().unwrap().revision, revision, "a drag must not paint or commit");

    // A click after the drags still picks.
    testing::click(&mut app, blue, Modifiers::NONE);
    assert!(near(foreground(&app), [0.0, 0.0, 1.0]), "a click after a drag picks blue: {:?}", foreground(&app));
}

#[test]
fn stroke_subpath_picks_foreground_from_canvas_and_strokes_only_that_subpath() {
    let mut app = app();
    super::open_subpaths(&mut app, "path.stroke", "Path 1", &[1], true);
    let id = app.framework.dialogs.stack().top().expect("Stroke Subpath is open");
    app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field("tool", "pencil".into());
    assert_eq!(shown_tool(&app), Tool::Eyedropper);

    click(&mut app, [90.5, 10.5], Modifiers::NONE);
    assert!(near(foreground(&app), [0.0, 0.0, 1.0]), "subpath dialog click picks blue: {:?}", foreground(&app));
    assert!(is_open(&app, id));
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("tool"), Some("pencil"));

    confirm(&mut app, id).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    assert!(layer.rgba(60, 38)[3] < 0.01, "unselected subpath 0 must stay untouched");
    let px = layer.rgba(60, 50);
    assert!(near([px[0], px[1], px[2]], [0.0, 0.0, 1.0]) && px[3] > 0.5, "subpath 1 must stroke in picked blue: {px:?}");
}

#[test]
fn options_bar_shows_eyedropper_while_stroke_path_is_open_and_restores_previous_tool_after_cancel() {
    let mut app = app();
    crate::tool_memory::select(&mut app, Tool::Move);
    app.sync_views();
    super::open_target(&mut app, "path.stroke", "Path 1", true);
    let id = app.framework.dialogs.stack().top().expect("Stroke Path is open");

    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 400.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    assert!(h.query_by_label("Sample Size:").is_some(), "Eyedropper Sample Size must show while Stroke Path is open");
    assert!(h.query_by_label("Auto-Select:").is_none(), "Move options must not show while Stroke Path is open");

    let mut app = h.into_state();
    cancel(&mut app, id).unwrap();
    assert_eq!(shown_tool(&app), Tool::Move, "previous tool shows again after Cancel");
}
