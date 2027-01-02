//! Minimum and Maximum with Preserve: Roundness in PSD smart filters, as `preserveShape` (#30885).
use super::*;
use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
use photocraft_geom::Size;
use std::sync::Arc;

const COMMANDS: [(&str, &str); 2] = [("filter.other.minimum", "Mnm "), ("filter.other.maximum", "Mxm ")];

fn filter(command: &str, params: J) -> SmartFilter {
    SmartFilter { command: command.into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true }
}

fn shape(value: &str) -> Value {
    enumv("preserveShape", value)
}

/// A filter entry of `command` whose settings are `fltr`.
fn item(command: &str, fltr: Descriptor) -> Descriptor {
    let mut item = item_for_filter(&filter(command, json!({"radius": 1}))).unwrap();
    set(&mut item, "Fltr", Value::Descriptor(fltr));
    item
}

#[test]
fn minimum_and_maximum_with_roundness_survive_a_psd_save_and_reopen() {
    let filters: Vec<SmartFilter> = COMMANDS.iter().map(|(command, _)| filter(command, json!({"radius": 2.3, "preserve": "roundness"}))).collect();
    let mut doc = Document::new("shape", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(doc.pixel_format());
    pixels.fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("red", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "red.pcraft".into(), bytes: Arc::new(bytes) };
    let mut smart = SmartObject::new(source, Affine::IDENTITY, Some(pixels));
    smart.smart_filters.extend(filters.iter().cloned());
    doc.layers[0] = Layer::new("shape", LayerContent::Smart(smart));
    let saved = crate::export(&doc, "psd", &crate::ExportOptions::default()).unwrap();
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    let opened = crate::import("shape.psd", &saved.bytes).unwrap();
    let LayerContent::Smart(back) = &opened.document.layers[0].content else { panic!("lost smart object") };
    assert_eq!(back.smart_filters, filters);
}

#[test]
fn roundness_is_written_as_preserve_shape_and_squareness_as_before() {
    for (command, class) in COMMANDS {
        let radius = || Descriptor::new(class).with("Rds ", unit(b"#Pxl", 2.3));
        let round = item_for_filter(&filter(command, json!({"radius": 2.3, "preserve": "roundness"}))).unwrap();
        assert_eq!(get_desc(&round, "Fltr"), Some(&radius().with("preserveShape", shape("roundness"))), "{command}");
        // Squareness, given or not, keeps the entry it had: the radius alone.
        for params in [json!({"radius": 2.3, "preserve": "squareness"}), json!({"radius": 2.3})] {
            let square = item_for_filter(&filter(command, params)).unwrap();
            assert_eq!(get_desc(&square, "Fltr"), Some(&radius()), "{command}");
        }
    }
}

#[test]
fn preserve_shape_opens_as_the_shape_it_names() {
    for (command, class) in COMMANDS {
        let radius = || Descriptor::new(class).with("Rds ", unit(b"#Pxl", 2.3));
        for value in ["roundness", "squareness"] {
            let opened = filter_from_item(&item(command, radius().with("preserveShape", shape(value))));
            assert_eq!(opened, filter(command, json!({"radius": 2.3, "preserve": value})), "{command} {value}");
        }
        // Without the key the filter is Squareness, which the command takes when `preserve` is left out.
        let opened = filter_from_item(&item(command, radius()));
        assert_eq!(opened, filter(command, json!({"radius": 2.3})), "{command}");
    }
}

#[test]
fn a_preserve_shape_photocraft_does_not_know_keeps_the_entry_verbatim() {
    for (command, class) in COMMANDS {
        let radius = || Descriptor::new(class).with("Rds ", unit(b"#Pxl", 2.3));
        for fltr in [
            radius().with("preserveShape", shape("triangularity")),
            radius().with("preserveShape", enumv("Shp ", "roundness")),
            radius().with("preserveShape", Value::Boolean(true)),
            radius().with("preserveShape", shape("roundness")).with("preserveShape", shape("squareness")),
        ] {
            let original = item(command, fltr.clone());
            let opened = filter_from_item(&original);
            assert_eq!(opened.command, UNSUPPORTED_FILTER, "{fltr:?}");
            assert_eq!(item_for_filter(&opened).unwrap().to_bytes(), original.to_bytes(), "kept as it was: {fltr:?}");
        }
    }
}

#[test]
fn the_other_radius_filters_are_unchanged() {
    for (command, class) in [("filter.blur.gaussianBlur", "GsnB"), ("filter.noise.median", "Mdn "), ("filter.other.highPass", "HghP")] {
        let written = item_for_filter(&filter(command, json!({"radius": 2.3}))).unwrap();
        assert_eq!(get_desc(&written, "Fltr"), Some(&Descriptor::new(class).with("Rds ", unit(b"#Pxl", 2.3))), "{command}");
        assert_eq!(filter_from_item(&written).params, json!({"radius": 2.3}), "{command}");
    }
}
