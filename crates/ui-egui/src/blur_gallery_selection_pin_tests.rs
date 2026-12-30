//! #29883: with a selection, Field Blur, Iris Blur and Tilt-Shift place their pins by the image, not by the selection.
//! The first pin starts in the middle of the image, pins can sit outside the selection and still blur inside it, and
//! the selection only limits where the blur shows. Spin Blur keeps the selection's bounds.

use craft::behavior::kurbo::Point;
use craft::imaging::ui::{BlurKind, BlurPins};
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::blur_pins::{COMMAND, IRIS, SPIN, TILT, initial};
use crate::canvas::testing::{clear_of_dialogs, click, control, shown};

/// The issue's document: 400 x 300 px.
const CANVAS: [f64; 4] = [0.0, 0.0, 400.0, 300.0];
/// The issue's selection, from (100,30) to (300,120), as `select.rect` takes it (x, y, width, height).
const SELECTION: [i64; 4] = [100, 30, 200, 90];

fn app_with(selection: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    if selection {
        select(&mut app, SELECTION);
    }
    app
}

fn select(app: &mut PhotocraftApp, r: [i64; 4]) {
    app.run("select.rect", json!({"x": r[0], "y": r[1], "width": r[2], "height": r[3]})).unwrap();
}

/// A layer with noise on it, so a blur shows in every pixel.
fn textured() -> Box<PhotocraftApp> {
    let mut app = app_with(false);
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#8A42B3"})).unwrap();
    app.run("filter.noise.addNoise", json!({"amount": 60})).unwrap();
    app
}

/// Every 5th pixel of the active layer, with its position.
fn pixels(app: &PhotocraftApp) -> Vec<((i32, i32), Vec<f32>)> {
    let st = app.session.active().unwrap();
    let surface = st.active_layer.and_then(|l| st.doc.layer(l)).and_then(|l| l.surface()).unwrap();
    (0..300).step_by(5).flat_map(|y| (0..400).step_by(5).map(move |x| (x, y))).map(|(x, y)| ((x, y), surface.pixel(x, y))).collect()
}

fn inside(r: [i64; 4], (x, y): (i32, i32)) -> bool {
    let (x, y) = (i64::from(x), i64::from(y));
    (r[0]..r[0] + r[2]).contains(&x) && (r[1]..r[1] + r[3]).contains(&y)
}

fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

/// The filters with pins placed so that, by the image, the selected area gets a blur it would not get by the selection.
fn filters() -> [(&'static str, Value); 3] {
    [
        // Sharp at the top right, blurred at the bottom left: both pins are outside the selection.
        (COMMAND, json!({"pins": [{"x": 0.95, "y": 0.05, "blur": 0.0}, {"x": 0.05, "y": 0.95, "blur": 40.0}]})),
        // A sharp iris around the middle of the image (200,150), below the selection.
        (IRIS, json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 30.0, "radiusX": 0.15, "radiusY": 0.15, "angle": 0.0, "roundness": 0.0, "feather": 0.5}]})),
        // The sharp band through the middle of the image, below the selection.
        (TILT, json!({"blur": 30.0, "centerX": 0.5, "centerY": 0.5, "angle": 0.0, "focus": 0.1, "transition": 0.15})),
    ]
}

/// Checks the run on `selection`: inside it the pixels are those of the same filter on the whole image, outside they
/// are the original ones, and the selection is kept.
fn check_selected_run(app: &mut PhotocraftApp, command: &str, params: &Value, selection: [i64; 4], run: impl FnOnce(&mut PhotocraftApp)) {
    let original = pixels(app);
    app.run(command, params.clone()).unwrap();
    let whole = pixels(app);
    app.run("edit.undo", json!({})).unwrap();
    assert!(original.iter().zip(&whole).any(|((at, a), (_, b))| inside(selection, *at) && !same(a, b)), "{command}: the filter blurs the selected area");
    select(app, selection);
    let before = app.session.active().unwrap().doc.selection.clone();
    run(app);
    let after = pixels(app);
    for (((at, original), (_, whole)), (_, got)) in original.iter().zip(&whole).zip(&after) {
        if inside(selection, *at) {
            assert!(same(got, whole), "{command}: at {at:?} inside the selection the blur is the one the image's pins give: {got:?}, want {whole:?}");
        } else {
            assert!(same(got, original), "{command}: at {at:?} outside the selection the pixel is unchanged: {got:?}, was {original:?}");
        }
    }
    assert_eq!(app.session.active().unwrap().doc.selection, before, "{command}: the selection is kept");
}

#[test]
fn field_iris_and_tilt_shift_start_in_the_middle_of_the_image_with_a_selection() {
    for command in [COMMAND, IRIS, TILT] {
        let (kind, bounds, start) = initial(&mut app_with(true), command).unwrap();
        assert_eq!(bounds, CANVAS, "{command}: the pins are fractions of the image");
        let pins = BlurPins::new(kind, bounds, start);
        let first = pins.to_document(&pins.pins[0]);
        assert_eq!((first.x, first.y), (200.0, 150.0), "{command}: the first pin starts in the middle of the image");
        // The ellipse and the band are fractions of the bounds' shorter side, so they keep the size they have
        // without a selection.
        let (kind, bounds, start) = initial(&mut app_with(false), command).unwrap();
        let without = BlurPins::new(kind, bounds, start);
        assert_eq!((pins.short_side(), pins.pins.clone()), (without.short_side(), without.pins), "{command}: the same pin as without a selection");
    }
}

#[test]
fn spin_blur_keeps_the_selections_bounds() {
    let (kind, bounds, _) = initial(&mut app_with(true), SPIN).unwrap();
    assert_eq!((kind, bounds), (BlurKind::Spin, [100.0, 30.0, 300.0, 120.0]));
    let (_, bounds, _) = initial(&mut app_with(false), SPIN).unwrap();
    assert_eq!(bounds, CANVAS);
}

/// The pins in the open dialog.
fn dialog_pins(app: &PhotocraftApp) -> Vec<Value> {
    match app.framework.dialogs.get::<HostedParamDialog>().and_then(|d| d.fields().get("pins").cloned()) {
        Some(FieldValue::Json(Value::Array(list))) => list,
        other => panic!("the dialog holds no pins: {other:?}"),
    }
}

#[test]
fn a_click_outside_the_selection_adds_a_pin_there() {
    for command in [COMMAND, IRIS] {
        let mut app = app_with(true);
        crate::filter_dialog::open(&mut app, command).unwrap();
        shown(&mut app);
        let before = dialog_pins(&app);
        clear_of_dialogs(&mut app, [20.0, 280.0]);
        click(&mut app, [20.0, 280.0], egui::Modifiers::NONE);
        let after = dialog_pins(&app);
        assert_eq!(after.len(), before.len() + 1, "{command}: the click outside the selection added no pin");
        let added = &after[after.len() - 1];
        let (x, y) = (added["x"].as_f64().unwrap() * 400.0, added["y"].as_f64().unwrap() * 300.0);
        assert!((x - 20.0).abs() < 3.0 && (y - 280.0).abs() < 3.0, "{command}: the pin lands at the click (20,280), not at ({x},{y})");
    }
}

#[test]
fn a_pin_can_be_dragged_outside_the_selection() {
    for command in [COMMAND, IRIS] {
        let (kind, bounds, start) = initial(&mut app_with(true), command).unwrap();
        let pins = BlurPins::new(kind, bounds, start);
        // A drag sets the pin from the document point it reaches.
        let (x, y) = pins.from_document(Point::new(380.0, 290.0));
        let mut moved = pins.pins[0];
        (moved.x, moved.y) = (x, y);
        let at = pins.to_document(&moved);
        assert_eq!((at.x.round(), at.y.round()), (380.0, 290.0), "{command}: the pin follows the drag past the selection");
    }
}

#[test]
fn pins_outside_the_selection_blur_inside_it_and_leave_the_rest() {
    for (command, params) in filters() {
        let mut app = textured();
        check_selected_run(&mut app, command, &params, SELECTION, |app| {
            app.run(command, params.clone()).unwrap();
        });
    }
}

#[test]
fn ok_in_the_dialog_blurs_by_the_image() {
    let mut app = textured();
    // The dialog's start pin: an iris in the middle of the image, below the selection.
    let params = json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 15.0, "radiusX": 0.35, "radiusY": 0.25, "angle": 0.0, "roundness": 0.0, "feather": 0.5}]});
    check_selected_run(&mut app, IRIS, &params, SELECTION, |app| {
        let id = crate::filter_dialog::open(app, IRIS).unwrap();
        shown(app);
        let pins = dialog_pins(app);
        assert_eq!((pins[0]["x"].as_f64(), pins[0]["y"].as_f64()), (Some(0.5), Some(0.5)), "the start pin is in the middle");
        let reply = control(app, "ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
        shown(app);
        assert!(reply.get("error").is_none_or(Value::is_null), "OK: {reply}");
        assert!(app.framework.dialogs.get::<HostedParamDialog>().is_none(), "OK closed the dialog");
    });
}

#[test]
fn last_filter_puts_the_pins_at_the_same_image_positions_after_the_selection_changed() {
    for (command, params) in filters() {
        let mut app = textured();
        // The filter first runs on another selection, then Last Filter repeats it on the issue's.
        select(&mut app, [10, 200, 120, 80]);
        app.run(command, params.clone()).unwrap();
        app.run("edit.undo", json!({})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        check_selected_run(&mut app, command, &params, SELECTION, |app| {
            app.run("filter.lastFilter", json!({})).unwrap();
        });
    }
}
