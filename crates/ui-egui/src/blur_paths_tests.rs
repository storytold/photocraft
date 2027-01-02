//! #1759: Path Blur's paths are drawn, bent and removed on the image, and OK applies them.
//!
//! Driven through the app's own frame, so a press passes the dialog and the canvas body as a mouse press does.

use craft::imaging::ui::blur_paths::{BlurPaths, MAX_PATHS, MAX_POINTS};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use egui::Modifiers;
use serde_json::{Value, json};

use photocraft_engine::smart_cmds::{PIN_SPACE, PIN_SPACE_OBJECT};

use crate::PhotocraftApp;
use crate::blur_paths::{COMMAND, paths_of, scale_for_proxy};
use crate::canvas::testing::{clear_of_dialogs, click, control, key, move_to, press, release, shown};

const BOUNDS: [f64; 4] = [0.0, 0.0, 400.0, 300.0];
const NONE: Modifiers = Modifiers::NONE;

/// A 400 × 300 document with a black block on white, which a blur along any path through it changes.
fn app_at(depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "depth": depth})).unwrap();
    app.run("select.rect", json!({"x": 150, "y": 100, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn app() -> Box<PhotocraftApp> {
    app_at(8)
}

/// Shows the whole picture at half size in the strip left of the dialog, which opens over the middle of the canvas.
fn beside_the_dialog(app: &mut PhotocraftApp) {
    crate::canvas::testing::window(app, egui::vec2(1600.0, 1000.0));
    shown(app);
    if let Some(i) = app.session.active_index().filter(|i| *i < app.ui.views.len()) {
        app.ui.views[i].zoom = 0.5;
        app.ui.views[i].clear_pending();
    }
    clear_of_dialogs(app, [60.0, 150.0]);
}

/// Opens Path Blur, with the picture beside its dialog.
fn open(app: &mut PhotocraftApp) {
    crate::filter_dialog::open(app, COMMAND).unwrap();
    beside_the_dialog(app);
}

fn fields(app: &PhotocraftApp) -> DialogFields {
    app.framework.dialogs.get::<HostedParamDialog>().expect("the Path Blur dialog is open").fields().clone()
}

/// The paths the open dialog holds.
fn paths(app: &PhotocraftApp) -> BlurPaths {
    paths_of(&fields(app), BOUNDS)
}

/// The `paths` field as the command gets it.
fn sent(app: &PhotocraftApp) -> Value {
    crate::filter_dialog::command_params(COMMAND, &fields(app))["paths"].clone()
}

/// Whether path `index` runs through `expected` (document pixels), within a pixel: the picture is shown at half size.
#[track_caller]
fn assert_points(app: &PhotocraftApp, index: usize, expected: &[[f64; 2]]) {
    let held = paths(app);
    let points: Vec<[f64; 2]> = held.paths[index].points.iter().map(|point| held.to_document(*point)).map(|at| [at.x, at.y]).collect();
    let close = points.len() == expected.len() && points.iter().zip(expected).all(|(a, b)| (a[0] - b[0]).abs() <= 1.0 && (a[1] - b[1]).abs() <= 1.0);
    assert!(close, "path {index} runs through {points:?}, not {expected:?}");
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    press(app, from, NONE);
    move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], NONE);
    move_to(app, to, NONE);
    release(app, to, NONE);
}

fn set(app: &mut PhotocraftApp, field: &str, value: Value) {
    let reply = control(app, "ui.dialog.set", json!({"dialog": "top", "field": field, "value": value}));
    assert!(reply.get("error").is_none(), "ui.dialog.set {field}: {reply}");
}

fn pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// Done when 1: the dialog opens with the command's straight path on the image, selected; the rows of that one line
/// are gone, Speed and Taper stay.
#[test]
fn path_blur_opens_with_its_straight_path_on_the_image() {
    let mut app = app();
    let spec = photocraft_engine::commands::find(COMMAND).unwrap().params;
    let rows: Vec<String> = crate::dialogs::filter_dialog::params(&mut app, COMMAND, spec).into_iter().map(|row| row.key).collect();
    for key in ["speed", "taper", "paths"] {
        assert!(rows.iter().any(|row| row == key), "the dialog has the {key} row: {rows:?}");
    }
    for key in ["startX", "startY", "endX", "endY"] {
        assert!(!rows.iter().any(|row| row == key), "the dialog has no {key} row: {rows:?}");
    }
    open(&mut app);
    let held = paths(&app);
    assert_eq!((held.paths.len(), held.selected), (1, Some(0)));
    assert_points(&app, 0, &[[80.0, 150.0], [320.0, 150.0]]);
    assert_eq!((held.paths[0].speed, held.paths[0].taper), (50.0, 0.0));
    assert_eq!(sent(&app), json!([{"points": [[0.2, 0.5], [0.8, 0.5]], "speed": 50.0, "taper": 0.0}]), "OK sends the path the dialog shows");
    assert!(crate::blur_pins::gallery_open(&app), "the canvas's presses are the paths' while the dialog is open");
}

/// Done when 2 and 6: a drag on the image draws a second path with the Speed and Taper the rows show; a click draws
/// none.
#[test]
fn a_drag_on_the_image_draws_a_path_and_a_click_draws_none() {
    let mut app = app();
    open(&mut app);
    set(&mut app, "speed", json!(120));
    set(&mut app, "taper", json!(30));
    assert_eq!((paths(&app).paths[0].speed, paths(&app).paths[0].taper), (120.0, 30.0), "the rows edit the selected path");

    click(&mut app, [100.0, 60.0], NONE);
    assert_eq!(paths(&app).paths.len(), 1, "a click draws no path");

    drag(&mut app, [100.0, 60.0], [300.0, 90.0]);
    let held = paths(&app);
    assert_eq!((held.paths.len(), held.selected), (2, Some(1)), "the drag drew a path and selected it");
    assert_points(&app, 1, &[[100.0, 60.0], [300.0, 90.0]]);
    assert_points(&app, 0, &[[80.0, 150.0], [320.0, 150.0]]);
    assert_eq!((held.paths[1].speed, held.paths[1].taper), (120.0, 30.0), "the new path takes the rows' values");
    assert_eq!(sent(&app).as_array().map(Vec::len), Some(2), "OK sends both paths");
}

/// Done when 3 and 4: dragging a point bends the path; a press on the selected path's line adds a point there;
/// Alt-click removes a point, and a path keeps two.
#[test]
fn points_are_moved_added_and_removed_on_the_image() {
    let mut app = app();
    open(&mut app);
    drag(&mut app, [320.0, 150.0], [300.0, 210.0]);
    assert_points(&app, 0, &[[80.0, 150.0], [300.0, 210.0]]);

    click(&mut app, [190.0, 180.0], NONE);
    assert_points(&app, 0, &[[80.0, 150.0], [190.0, 180.0], [300.0, 210.0]]);
    drag(&mut app, [190.0, 180.0], [190.0, 100.0]);
    assert_points(&app, 0, &[[80.0, 150.0], [190.0, 100.0], [300.0, 210.0]]);
    assert_eq!(sent(&app)[0]["points"].as_array().map(Vec::len), Some(3), "OK sends the bent path");

    click(&mut app, [190.0, 100.0], Modifiers::ALT);
    assert_points(&app, 0, &[[80.0, 150.0], [300.0, 210.0]]);
    click(&mut app, [80.0, 150.0], Modifiers::ALT);
    assert_points(&app, 0, &[[80.0, 150.0], [300.0, 210.0]]);
}

/// Done when 5: Delete removes the selected path, and OK with no path left changes no pixel.
#[test]
fn delete_removes_the_selected_path_and_no_path_blurs_nothing() {
    let mut app = app();
    open(&mut app);
    drag(&mut app, [100.0, 60.0], [300.0, 90.0]);
    assert_eq!(paths(&app).selected, Some(1));
    // A click on a point of the other path selects it and gives the paths the keyboard.
    click(&mut app, [80.0, 150.0], NONE);
    assert_eq!(paths(&app).selected, Some(0));
    let past = steps(&app);
    key(&mut app, egui::Key::Delete, NONE);
    let held = paths(&app);
    assert_eq!((held.paths.len(), held.selected), (1, Some(0)), "Delete removed the selected path");
    assert_eq!(steps(&app), past, "Delete reached no command of the document");
    assert_points(&app, 0, &[[100.0, 60.0], [300.0, 90.0]]);

    click(&mut app, [100.0, 60.0], NONE);
    key(&mut app, egui::Key::Backspace, NONE);
    assert_eq!(paths(&app).paths.len(), 0, "the last path goes too");
    assert_eq!(sent(&app), json!([]), "OK sends the empty list");
    let (before, past) = (pixels(&app), steps(&app));
    control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert_eq!(pixels(&app), before, "no path blurs nothing");
    assert_eq!(steps(&app), past + 1);
}

/// Done when 6: the Speed and Taper rows show the selected path's values and follow the selection; paths set through
/// the automation interface keep their own values.
#[test]
fn the_speed_and_taper_rows_are_the_selected_paths() {
    let mut app = app();
    open(&mut app);
    let two = json!([
        {"points": [[0.2, 0.5], [0.8, 0.5]], "speed": 200.0, "taper": 10.0},
        {"points": [[0.25, 0.2], [0.75, 0.3]], "speed": 20.0, "taper": 60.0},
    ]);
    set(&mut app, "paths", two.clone());
    assert_eq!(sent(&app), two, "the rows did not overwrite a path's own values");
    assert_eq!((fields(&app).number("speed"), fields(&app).number("taper")), (Some(200.0), Some(10.0)), "the rows show the selected path");

    // The second path's line.
    click(&mut app, [200.0, 75.0], NONE);
    assert_eq!(paths(&app).selected, Some(1));
    assert_eq!(sent(&app), two, "selecting a path changes none");
    assert_eq!((fields(&app).number("speed"), fields(&app).number("taper")), (Some(20.0), Some(60.0)), "the rows follow the selection");

    set(&mut app, "speed", json!(77));
    let held = paths(&app);
    assert_eq!((held.paths[0].speed, held.paths[1].speed, held.paths[1].taper), (200.0, 77.0, 60.0), "Speed edits the selected path only");
}

/// Done when 7 and 11: OK applies every path in one history step, at each bit depth, and sends only the command's own
/// parameters.
#[test]
fn ok_applies_every_path_in_one_step_at_each_depth() {
    for depth in [8, 16, 32] {
        let mut app = app_at(depth);
        open(&mut app);
        drag(&mut app, [100.0, 60.0], [300.0, 90.0]);
        click(&mut app, [200.0, 75.0], NONE);
        drag(&mut app, [200.0, 75.0], [200.0, 130.0]);
        assert_eq!(paths(&app).paths.iter().map(|path| path.points.len()).collect::<Vec<_>>(), [2, 3], "{depth}-bit: a straight and a bent path");

        let params = crate::filter_dialog::command_params(COMMAND, &fields(&app));
        let schema = photocraft_engine::commands::find(COMMAND).and_then(photocraft_engine::param_schema::of).unwrap();
        for key in params.as_object().unwrap().keys() {
            assert!(schema.has_key(key), "{depth}-bit: OK sends `{key}`, which the command does not take");
        }
        let (before, past) = (pixels(&app), steps(&app));
        let reply = control(&mut app, "ui.dialog.confirm", json!({"dialog": "top"}));
        assert!(reply.get("error").is_none(), "{depth}-bit: {reply}");
        assert_eq!(steps(&app), past + 1, "{depth}-bit: one history step");
        assert_ne!(pixels(&app), before, "{depth}-bit: the paths blurred the block");
        assert!(app.framework.dialogs.get::<HostedParamDialog>().is_none(), "{depth}-bit: OK closed the dialog");
    }
}

/// Done when 7: a preview on a proxy smaller by `k` divides each path's speed, a length in document pixels, once;
/// taper and points stay.
#[test]
fn proxy_previews_scale_each_paths_speed() {
    let mut params = json!({"speed": 50.0, "paths": [
        {"points": [[0.2, 0.5], [0.8, 0.5]], "speed": 120.0, "taper": 40.0},
        {"points": [[0.1, 0.1], [0.9, 0.9]], "taper": 5.0},
        "no path", 7, null, {"speed": "fast"},
    ]});
    let untouched = params.clone();
    scale_for_proxy(&mut params, 1);
    assert_eq!(params, untouched, "a full-size preview changes nothing");
    scale_for_proxy(&mut params, 4);
    assert_eq!(params["paths"][0], json!({"points": [[0.2, 0.5], [0.8, 0.5]], "speed": 30.0, "taper": 40.0}));
    for index in 1..6 {
        assert_eq!(params["paths"][index], untouched["paths"][index], "entry {index} has no speed to scale");
    }
    for mut hostile in [json!(null), json!([]), json!({"paths": 3}), json!({"paths": {"speed": 8}})] {
        let before = hostile.clone();
        scale_for_proxy(&mut hostile, 4);
        assert_eq!(hostile, before);
    }
}

/// Done when 8: paths no one could draw are cleaned and never panic: values that are no numbers, far out of range,
/// too many paths and points, a selection past the end.
#[test]
fn hostile_paths_are_cleaned() {
    let mut app = app();
    open(&mut app);
    let long: Vec<[f64; 2]> = (0..200).map(|n| [f64::from(n) / 200.0, 0.5]).collect();
    let mut many: Vec<Value> = (0..40).map(|_| json!({"points": [[0.1, 0.1], [0.9, 0.9]]})).collect();
    many.push(json!({"points": long, "speed": 1.0e300, "taper": -1.0e300}));
    let cases = [
        json!([{"points": [[-5.0, 2.0], [1.0e300, -1.0e300]], "speed": 1.0e20, "taper": 1.0e20}, {"points": [[0.5, 0.5]]}, {"points": "none"}, 4, "x", null]),
        Value::Array(many),
        json!("text"),
        json!({"points": [[0.1, 0.1], [0.9, 0.9]]}),
        json!([[0.1, 0.1], [0.9, 0.9]]),
    ];
    for (case, selected) in cases.into_iter().zip([99, -7, 0, 3, 1]) {
        set(&mut app, "paths", case.clone());
        let dialog = app.framework.dialogs.get_mut::<HostedParamDialog>().unwrap();
        dialog.set_field("selected", FieldValue::Int(selected));
        dialog.set_field("selectedPoint", FieldValue::Int(selected));
        shown(&mut app);
        // The paths still take a drag and a key.
        drag(&mut app, [30.0, 280.0], [90.0, 290.0]);
        key(&mut app, egui::Key::ArrowDown, NONE);
        let held = paths(&app);
        assert!(held.paths.len() <= MAX_PATHS, "{case}");
        assert!(held.selected.is_none_or(|index| index < held.paths.len()), "{case}");
        for path in &held.paths {
            assert!((2..=MAX_POINTS).contains(&path.points.len()), "{case}");
            assert!(path.points.iter().flatten().all(|value| (0.0..=1.0).contains(value)), "{case}");
            assert!((0.0..=500.0).contains(&path.speed) && (0.0..=100.0).contains(&path.taper), "{case}");
        }
    }
}

/// A smart object over the block: Path Blur becomes a smart filter that can be reopened.
fn make_object(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 50, "width": 200, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
}

fn recorded(app: &PhotocraftApp) -> serde_json::Map<String, Value> {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Smart(sm) => sm.smart_filters[0].params.as_object().cloned().unwrap(),
        _ => panic!("a smart object"),
    }
}

/// Done when 9: reopening a Path Blur smart filter shows the paths it recorded, in the object's space, and a filter
/// recorded with the one straight line of the flat parameters shows that line; OK without a change keeps both.
#[test]
fn a_reopened_smart_filter_shows_its_recorded_paths() {
    let bent = json!([{"points": [[0.1, 0.2], [0.5, 0.9], [0.9, 0.3]], "speed": 90.0, "taper": 25.0}, {"points": [[0.3, 0.3], [0.6, 0.6]], "speed": 10.0, "taper": 0.0}]);
    let cases = [
        (json!({"paths": bent, "speed": 33, "taper": 3}), bent.clone()),
        (
            json!({"startX": 0.1, "startY": 0.25, "endX": 0.9, "endY": 0.75, "speed": 80, "taper": 12}),
            json!([{"points": [[0.1, 0.25], [0.9, 0.75]], "speed": 80.0, "taper": 12.0}]),
        ),
    ];
    for (params, expected) in cases {
        let mut app = app();
        make_object(&mut app);
        app.run(COMMAND, params.clone()).unwrap();
        let record = recorded(&app);
        assert_eq!(record.get(PIN_SPACE), Some(&json!(PIN_SPACE_OBJECT)), "a new filter's paths are fractions of the object");
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let target = crate::smart_filter_dialog::target(&app, layer, 0).unwrap();
        crate::filter_dialog::open_smart_edit(&mut app, COMMAND, &record, target).unwrap();
        beside_the_dialog(&mut app);
        assert_eq!(sent(&app), expected, "{params}: the dialog holds the recorded paths");
        assert!(crate::blur_pins::object_space(&fields(&app)), "{params}");
        let speed = expected[0]["speed"].as_f64();
        assert_eq!(fields(&app).number("speed"), speed, "{params}: the Speed row shows the first path's, which is selected");
        // The object lies at (100, 50) to (300, 150): the first path's start is drawn there, and a drag moves it.
        let start = [100.0 + expected[0]["points"][0][0].as_f64().unwrap() * 200.0, 50.0 + expected[0]["points"][0][1].as_f64().unwrap() * 100.0];
        drag(&mut app, start, [start[0], start[1] + 20.0]);
        let moved = sent(&app)[0]["points"][0][1].as_f64().unwrap();
        assert!(
            (moved - (expected[0]["points"][0][1].as_f64().unwrap() + 0.2)).abs() < 0.02,
            "{params}: the start moved 20 of the object's 100 px down, to {moved}"
        );
        assert_eq!(sent(&app)[0]["speed"].as_f64(), speed, "{params}: moving a point keeps the path's speed");
    }
}

/// Done when 10: after a press on the image the keys are the paths': the arrows move the selected point one document
/// pixel, ten with Shift. While a row of the dialog holds the keyboard, its keys are the row's: Delete there removes no
/// path.
#[test]
fn the_keys_move_the_selected_point_after_a_press_on_the_image() {
    let mut app = app();
    open(&mut app);
    assert!(app.ctx().memory(|memory| memory.focused().is_some()), "the dialog opens with the keyboard in a row");
    key(&mut app, egui::Key::Delete, NONE);
    key(&mut app, egui::Key::Backspace, NONE);
    key(&mut app, egui::Key::ArrowDown, NONE);
    // The row that holds the keyboard is Speed, which the keys may edit; the path and its points stay.
    assert_eq!(sent(&app).as_array().map(Vec::len), Some(1), "a row's Delete removes no path");
    assert_eq!(sent(&app)[0]["points"], json!([[0.2, 0.5], [0.8, 0.5]]), "a row's arrow moves no point");

    let past = steps(&app);
    click(&mut app, [320.0, 150.0], NONE);
    assert_eq!((paths(&app).selected, paths(&app).point), (Some(0), Some(1)));
    key(&mut app, egui::Key::ArrowDown, NONE);
    key(&mut app, egui::Key::ArrowLeft, NONE);
    assert_points(&app, 0, &[[80.0, 150.0], [319.0, 151.0]]);
    key(&mut app, egui::Key::ArrowUp, Modifiers::SHIFT);
    key(&mut app, egui::Key::ArrowRight, Modifiers::SHIFT);
    let held = paths(&app);
    let end = held.to_document(held.paths[0].points[1]);
    assert!((end.x - 329.0).abs() < 1e-6 && (end.y - 141.0).abs() < 1e-6, "Shift moves ten pixels: {end:?}");
    assert_eq!(steps(&app), past, "the keys reach no command of the document");
}
