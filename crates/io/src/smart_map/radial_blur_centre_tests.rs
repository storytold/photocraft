//! Radial Blur centres in PSD smart filters, using the descriptor measured in #30154.
use super::*;
use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
use photocraft_geom::Size;
use std::sync::Arc;

fn radial(params: J) -> SmartFilter {
    SmartFilter { command: "filter.blur.radialBlur".into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true }
}

fn point(x: f64, y: f64) -> Descriptor {
    Descriptor::new("Pnt ").with("Hrzn", Value::Double(x)).with("Vrtc", Value::Double(y))
}

fn item(centre: Value) -> Descriptor {
    let fltr =
        Descriptor::new("RdlB").with("Amnt", Value::Integer(33)).with("BlrM", enumv("BlrM", "Zm  ")).with("BlrQ", enumv("BlrQ", "Drft")).with("Cntr", centre);
    let mut item = item_for_filter(&radial(json!({}))).unwrap();
    set(&mut item, "Fltr", Value::Descriptor(fltr));
    item
}

#[test]
fn a_moved_centre_survives_a_psd_save_and_reopen_without_a_warning() {
    let filter = radial(json!({"amount": 33, "method": "zoom", "quality": "draft", "centerX": 0.3, "centerY": 0.6}));
    let mut doc = Document::new("blur", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(doc.pixel_format());
    pixels.fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("red", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "red.pcraft".into(), bytes: Arc::new(bytes) };
    let mut smart = SmartObject::new(source, Affine::IDENTITY, Some(pixels));
    smart.smart_filters.push(filter.clone());
    doc.layers[0] = Layer::new("blur", LayerContent::Smart(smart));
    let saved = crate::export(&doc, "psd", &crate::ExportOptions::default()).unwrap();
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    let opened = crate::import("blur.psd", &saved.bytes).unwrap();
    let LayerContent::Smart(back) = &opened.document.layers[0].content else { panic!("lost smart object") };
    assert_eq!(back.smart_filters, [filter]);
}

#[test]
fn an_explicit_centre_round_trips_in_the_measured_form_even_in_the_middle() {
    for (x, y) in [(0.3, 0.6), (0.5, 0.5)] {
        let original = item(Value::Descriptor(point(x, y)));
        let filter = filter_from_item(&Descriptor::from_bytes(&original.to_bytes()).unwrap());
        assert_eq!(filter, radial(json!({"amount": 33, "method": "zoom", "quality": "draft", "centerX": x, "centerY": y})));
        assert_eq!(item_for_filter(&filter).unwrap().to_bytes(), original.to_bytes());
    }
}

#[test]
fn a_missing_coordinate_defaults_to_the_middle_and_only_opening_clamps_a_centre() {
    for (params, x, y) in
        [(json!({"centerX": 0.25}), 0.25, 0.5), (json!({"centerY": 1.0}), 0.5, 1.0), (json!({"centerX": 1.0078125, "centerY": -0.5}), 1.0078125, -0.5)]
    {
        let written = item_for_filter(&radial(params)).unwrap();
        assert_eq!(get_desc(&written, "Fltr").unwrap().get("Cntr"), Some(&Value::Descriptor(point(x, y))));
        let back = filter_from_item(&written);
        assert_eq!(back, radial(json!({"amount": 10, "method": "spin", "quality": "good", "centerX": x.clamp(0.0, 1.0), "centerY": y.clamp(0.0, 1.0)})));
    }
}

#[test]
fn unrecognised_centres_leave_the_whole_filter_intact() {
    let valid = point(0.3, 0.6);
    for centre in [
        Value::Integer(1),
        Value::GlobalObject(valid.clone()),
        Value::Descriptor(Descriptor::new("Pnt ").with("Vrtc", Value::Double(0.6))),
        Value::Descriptor(valid.clone().with("Hrzn", Value::Double(0.3))),
        Value::Descriptor(valid.clone().with("extra", Value::Double(0.0))),
        Value::Descriptor(Descriptor::new("Pnt ").with("Hrzn", Value::Integer(1)).with("Vrtc", Value::Double(0.6))),
        Value::Descriptor(Descriptor::new("Pnt ").with("Hrzn", Value::Double(0.3)).with("Vrtc", unit(b"#Prc", 60.0))),
        Value::Descriptor(point(f64::NAN, 0.6)),
        Value::Descriptor(point(0.3, f64::INFINITY)),
        Value::Descriptor(Descriptor { class_id: Id::new("other"), ..valid }),
    ] {
        let original = item(centre);
        let filter = filter_from_item(&original);
        assert_eq!(filter.command, UNSUPPORTED_FILTER);
        assert_eq!(item_for_filter(&filter).unwrap().to_bytes(), original.to_bytes());
    }
}
