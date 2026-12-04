//! Blur Gallery glue: the bounds a dialog opens with, and the engine's pin payload per kind.

use craft::imaging::ui::{BlurKind, BlurPin, BlurPins, IrisShape, TiltBand};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use serde_json::json;

use photocraft_engine::smart_cmds::{PIN_SPACE, PIN_SPACE_OBJECT};

use crate::PhotocraftApp;
use crate::blur_pins::{COMMAND, IRIS, SPIN, document_bounds, initial, kind_of, object_space, pins_of, seed_saved_space, write_pins};

fn app_with(selection: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    if selection {
        app.run("select.rect", json!({"x": 100, "y": 50, "width": 200, "height": 100})).unwrap();
    }
    app
}

#[test]
fn it_opens_with_one_selected_pin_in_the_middle_of_the_bounds() {
    for (selection, want) in [(false, [0.0, 0.0, 400.0, 300.0]), (true, [100.0, 50.0, 300.0, 150.0])] {
        let mut app = app_with(selection);
        crate::filter_dialog::open(&mut app, COMMAND).unwrap();
        assert!(app.framework.dialogs.get::<HostedParamDialog>().is_some(), "the dialog is hosted");
        let (kind, bounds, start) = initial(&mut app, COMMAND).unwrap();
        assert_eq!((kind, bounds), (BlurKind::Field, want));
        let pins = BlurPins::new(kind, bounds, start);
        assert_eq!((pins.pins.len(), pins.selected, pins.bounds), (1, Some(0), want));
    }
    assert!(initial(&mut app_with(false), "filter.gaussianBlur").is_none());
}

/// The pins of each kind, written as the engine's command keys and read back.
#[test]
fn each_kind_writes_the_engines_pin_payload() {
    let bounds = [0.0, 0.0, 400.0, 300.0];
    let mut iris = BlurPin::new(0.5, 0.5, 20.0);
    iris.iris = Some(IrisShape::new(0.2, 0.1, 30.0, 40.0, 0.5));
    // Spin has neither roundness nor feather, so its pin carries the Spin defaults for both.
    let spin_shape = IrisShape::spin();
    let mut spin = BlurPin::new(0.5, 0.5, 20.0);
    spin.iris = Some(IrisShape::new(0.2, 0.1, 30.0, spin_shape.roundness, spin_shape.feather));
    let mut tilt = BlurPin::new(0.4, 0.6, 20.0);
    tilt.tilt = Some(TiltBand::new(20.0, 0.2, 0.3));
    let table = [
        (COMMAND, BlurPin::new(0.5, 0.5, 20.0), vec!["blur", "x", "y"]),
        (IRIS, iris, vec!["angle", "blur", "feather", "radiusX", "radiusY", "roundness", "x", "y"]),
        (SPIN, spin, vec!["angle", "blurAngle", "radiusX", "radiusY", "x", "y"]),
    ];
    for (command, start, keys) in table {
        let kind = kind_of(command).unwrap();
        let pins = BlurPins::new(kind, bounds, start);
        let mut fields = DialogFields::new();
        write_pins(&pins, |k, v| fields.set(k, v));
        let Some(FieldValue::Json(list)) = fields.get("pins") else { panic!("{command}: pins are Json") };
        let mut got: Vec<&str> = list[0].as_object().unwrap().keys().map(String::as_str).collect();
        got.sort_unstable();
        assert_eq!(got, keys, "{command}");
        for top in ["centerX", "radiusX"] {
            assert!(!fields.contains(top), "{command}: no top-level {top}");
        }
        assert_eq!(pins_of(&fields, kind, bounds), pins, "{command}: round trip");
    }
    let pins = BlurPins::new(BlurKind::TiltShift, bounds, tilt);
    let mut fields = DialogFields::new();
    write_pins(&pins, |k, v| fields.set(k, v));
    for key in ["centerX", "centerY", "angle", "focus", "transition", "blur"] {
        assert!(fields.number(key).is_some(), "Tilt-Shift {key}");
    }
    assert!(!fields.contains("pins"));
    assert_eq!(pins_of(&fields, BlurKind::TiltShift, bounds), pins);
    // The untagged read of an array of objects is a list of Json: the same pins.
    let mut fields = DialogFields::new();
    fields.set("pins", FieldValue::List(vec![FieldValue::Json(json!({"x": 0.1, "y": 0.2, "blur": 7.0}))]));
    assert_eq!(pins_of(&fields, BlurKind::Field, bounds).pins, vec![BlurPin::new(0.1, 0.2, 7.0)]);
}

/// A smart object over the (100,50)-(300,150) block of a 400x300 document, left as the active layer.
fn make_object(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 50, "width": 200, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
}

/// #13558: a Blur Gallery filter on a Smart Object places its pins on the object, so the dialog's
/// bounds are the object's, not the canvas's. The same bounds serve reopening a smart filter.
#[test]
fn a_smart_object_dialog_takes_the_object_bounds() {
    let mut app = app_with(false);
    make_object(&mut app);
    let (_, bounds, _) = initial(&mut app, COMMAND).unwrap();
    assert_eq!(bounds, [100.0, 50.0, 300.0, 150.0]);
    // A plain pixel layer keeps the canvas.
    let mut plain = app_with(false);
    assert_eq!(initial(&mut plain, COMMAND).unwrap().1, [0.0, 0.0, 400.0, 300.0]);
}

/// A smart filter saved before the pins followed the object (#13558) has its pins as fractions of the canvas, as the
/// engine renders it: reopening it puts the pins over the canvas; one recorded with `pinSpace` `object` over the object.
#[test]
fn a_saved_filter_opens_over_the_space_its_pins_were_saved_in() {
    let mut app = app_with(false);
    make_object(&mut app);
    let recorded = |v: serde_json::Value| v.as_object().cloned().unwrap();
    let mut legacy = DialogFields::new();
    seed_saved_space(&mut legacy, COMMAND, &recorded(json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 10.0}]})));
    assert!(!object_space(&legacy), "no recorded space is the canvas");
    assert_eq!(document_bounds(&mut app, object_space(&legacy)), Some([0.0, 0.0, 400.0, 300.0]));
    let mut saved = DialogFields::new();
    seed_saved_space(&mut saved, COMMAND, &recorded(json!({PIN_SPACE: PIN_SPACE_OBJECT, "pins": []})));
    assert!(object_space(&saved));
    assert_eq!(document_bounds(&mut app, object_space(&saved)), Some([100.0, 50.0, 300.0, 150.0]));
    // A new dialog has no space yet and is for the object.
    assert!(object_space(&DialogFields::new()));
}

/// The object's bounds are not kept past an edit: moving the object moves the bounds the dialog opens with.
#[test]
fn the_object_bounds_follow_the_object_after_an_edit() {
    let mut app = app_with(false);
    make_object(&mut app);
    assert_eq!(initial(&mut app, COMMAND).unwrap().1, [100.0, 50.0, 300.0, 150.0]);
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("edit.transform", json!({"layer": layer, "matrix": [1, 0, 0, 1, 10, 5], "interpolation": "nearest"})).unwrap();
    assert_eq!(initial(&mut app, COMMAND).unwrap().1, [110.0, 55.0, 310.0, 155.0]);
}

#[test]
fn reopening_a_blur_filter_shows_the_pin_after_a_flip() {
    let mut app = app_with(false);
    make_object(&mut app);
    app.run(COMMAND, json!({"pins": [{"x": 0.25, "y": 0.25, "blur": 8.0}]})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("edit.transform", json!({"layer": layer.0, "matrix": [-1, 0, 0, 1, 400, 0], "interpolation": "nearest"})).unwrap();
    let recorded = edit_smart(&mut app, |sm| sm.smart_filters[0].params.as_object().cloned().unwrap());
    let target = crate::smart_filter_dialog::target(&app, layer, 0).unwrap();
    crate::filter_dialog::open_smart_edit(&mut app, COMMAND, &recorded, target).unwrap();
    let bounds = document_bounds(&mut app, true).unwrap();
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("the dialog is hosted");
    let pins = pins_of(dialog.fields(), kind_of(COMMAND).unwrap(), bounds);
    assert!((pins.pins[0].x - 0.75).abs() < 1e-6);
    assert!((pins.pins[0].y - 0.25).abs() < 1e-6);
}

#[test]
fn outside_and_fallback_pins_match_the_renderer() {
    let bounds = [0.0, 0.0, 100.0, 100.0];
    let mut fields = DialogFields::new();
    fields.set("pins", FieldValue::Json(json!([{"x": -0.2, "y": 1.3, "blur": 5.0}])));
    let pins = pins_of(&fields, kind_of(COMMAND).unwrap(), bounds);
    assert_eq!((pins.pins[0].x, pins.pins[0].y), (-0.2, 1.3));
    fields.set("pins", FieldValue::Json(json!([])));
    fields.set("centerX", FieldValue::Number(0.6));
    fields.set("centerY", FieldValue::Number(0.4));
    let fallback = pins_of(&fields, kind_of(COMMAND).unwrap(), bounds);
    assert_eq!(fallback.pins.len(), 1);
    assert_eq!((fallback.pins[0].x, fallback.pins[0].y), (0.6, 0.4));
}

#[test]
fn sequence_form_pin_opens_at_its_recorded_position() {
    let mut fields = DialogFields::new();
    fields.set("pins", FieldValue::Json(json!([[0.25, 0.5, 12.0]])));
    let pins = pins_of(&fields, kind_of(COMMAND).unwrap(), [0.0, 0.0, 100.0, 100.0]);
    assert_eq!((pins.pins[0].x, pins.pins[0].y, pins.pins[0].amount), (0.25, 0.5, 12.0));
}

#[test]
fn deserialized_sequence_pins_survive_opening_and_saving() {
    let fields: DialogFields = serde_json::from_value(json!({"pins": [[0.25, 0.5, 12.0], [0.75, 0.25, 8.0]]})).unwrap();
    let bounds = [0.0, 0.0, 100.0, 100.0];
    let pins = pins_of(&fields, BlurKind::Field, bounds);
    assert_eq!(pins.pins.len(), 2);
    assert_eq!((pins.pins[0].x, pins.pins[0].y, pins.pins[0].amount), (0.25, 0.5, 12.0));
    assert_eq!((pins.pins[1].x, pins.pins[1].y, pins.pins[1].amount), (0.75, 0.25, 8.0));
    let mut saved = DialogFields::new();
    write_pins(&pins, |k, v| saved.set(k, v));
    assert_eq!(pins_of(&saved, BlurKind::Field, bounds).pins, pins.pins);
}

/// Changes the smart object of the active layer, as an earlier version left its filter or its source.
fn edit_smart<T>(app: &mut PhotocraftApp, change: impl FnOnce(&mut photocraft_doc::SmartObject) -> T) -> T {
    app.session
        .edit("test setup", |doc, active| match &mut doc.layer_mut(active.unwrap()).unwrap().content {
            photocraft_doc::LayerContent::Smart(sm) => Ok(change(sm)),
            _ => panic!("a smart object"),
        })
        .unwrap()
}

/// Editing a Blur Gallery filter saved before pins followed the object keeps it canvas-relative, Path Blur included
/// (its generic dialog must not stamp the object space on it): the dialog opens with `pinSpace` canvas and no row for it.
#[test]
fn editing_an_old_blur_gallery_filter_keeps_it_canvas_relative() {
    const PATH: &str = "filter.blurGallery.pathBlur";
    for command in [PATH, COMMAND] {
        let mut app = app_with(false);
        make_object(&mut app);
        app.run(command, json!({})).unwrap();
        edit_smart(&mut app, |sm| sm.smart_filters[0].params.as_object_mut().unwrap().remove(PIN_SPACE));
        let recorded = edit_smart(&mut app, |sm| sm.smart_filters[0].params.as_object().cloned().unwrap());
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let target = crate::smart_filter_dialog::target(&app, layer, 0).unwrap();
        crate::filter_dialog::open_smart_edit(&mut app, command, &recorded, target).unwrap();
        let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("the dialog is hosted");
        assert!(!object_space(dialog.fields()), "{command}: an old record is canvas-relative");
        assert!(dialog.fields().get(PIN_SPACE).is_some_and(|v| matches!(v, FieldValue::Text(t) if t == "canvas")), "{command}");
    }
}

/// The bounds are not remembered when they could not be worked out: a linked source that is not there yet says nothing
/// about the next pass, in which the file may be (no edit, so the document's revision is the same).
#[test]
fn bounds_that_could_not_be_worked_out_are_asked_again() {
    let mut app = app_with(false);
    make_object(&mut app);
    let source = photocraft_doc::Document::with_background(
        "source",
        photocraft_geom::Size::new(40, 20),
        photocraft_doc::ColorMode::Rgb,
        photocraft_doc::SampleType::U8,
        photocraft_color::Color::rgb(1.0, 0.0, 0.0),
    );
    let path = std::env::temp_dir().join(format!("pcraft-pins-{}-{}.pcraft", std::process::id(), source.id.0));
    let _ = std::fs::remove_file(&path);
    edit_smart(&mut app, |sm| sm.source = photocraft_doc::SmartSource::Linked { path: path.to_string_lossy().into_owned() });
    assert_eq!(initial(&mut app, COMMAND).unwrap().1, [0.0, 0.0, 400.0, 300.0], "no file yet: the canvas");
    std::fs::write(&path, photocraft_engine::smart_cmds::encode_source(&source).unwrap()).unwrap();
    let found = initial(&mut app, COMMAND).unwrap().1;
    let _ = std::fs::remove_file(&path);
    assert_ne!(found, [0.0, 0.0, 400.0, 300.0], "the file is there now, with no edit in between: the object");
}

/// Content that is there but has no bounds (a fully transparent source) is an answer too: it is not worked out again
/// on every pass while the document stays as it is. Seen by changing the file under the same revision: the answer
/// stays the canvas, where bounds that were never kept would find the new content.
#[test]
fn bounds_of_a_transparent_object_are_kept_for_the_revision() {
    let mut app = app_with(false);
    make_object(&mut app);
    let size = photocraft_geom::Size::new(40, 20);
    let transparent = photocraft_doc::Document::new("source", size, photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
    let red = photocraft_doc::Document::with_background(
        "source",
        size,
        photocraft_doc::ColorMode::Rgb,
        photocraft_doc::SampleType::U8,
        photocraft_color::Color::rgb(1.0, 0.0, 0.0),
    );
    let path = std::env::temp_dir().join(format!("pcraft-pins-clear-{}-{}.pcraft", std::process::id(), red.id.0));
    std::fs::write(&path, photocraft_engine::smart_cmds::encode_source(&transparent).unwrap()).unwrap();
    edit_smart(&mut app, |sm| sm.source = photocraft_doc::SmartSource::Linked { path: path.to_string_lossy().into_owned() });
    let canvas = rect_of(&mut app);
    assert_eq!(initial(&mut app, COMMAND).unwrap().1, canvas, "nothing to bound: the canvas");
    std::fs::write(&path, photocraft_engine::smart_cmds::encode_source(&red).unwrap()).unwrap();
    let again = initial(&mut app, COMMAND).unwrap().1;
    let _ = std::fs::remove_file(&path);
    assert_eq!(again, canvas, "the answer is kept until the document changes");
}

/// The canvas of the active document, as the dialog's bounds name it.
fn rect_of(app: &mut PhotocraftApp) -> [f64; 4] {
    let b = app.session.active().unwrap().doc.bounds();
    [f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1)]
}
