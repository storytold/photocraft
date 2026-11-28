//! Blur Gallery glue: the bounds a dialog opens with, and the engine's pin payload per kind.

use craft::imaging::ui::{BlurKind, BlurPin, BlurPins, IrisShape, TiltBand};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use serde_json::json;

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
    seed_saved_space(&mut saved, COMMAND, &recorded(json!({"pinSpace": "object", "pins": []})));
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
