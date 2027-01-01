//! Oil Paint in PSD smart filters, with the keys of the recorded step in #31315. Not checked against a PSD saved by the
//! reference application.
use super::*;
use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
use photocraft_geom::Size;
use std::sync::Arc;

fn oil_paint(params: J) -> SmartFilter {
    SmartFilter { command: "filter.stylize.oilPaint".into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true }
}

fn changed() -> J {
    json!({"stylization": 6.5, "cleanliness": 3.25, "scale": 2.0, "bristleDetail": 7.5, "lighting": false, "angle": 45, "shine": 2.5})
}

/// The `oilPaint` settings descriptor as Photoshop writes it, for `changed`.
fn settings() -> Descriptor {
    Descriptor::new("oilPaint")
        .with("lightingOn", Value::Boolean(false))
        .with("stylization", Value::Double(6.5))
        .with("cleanliness", Value::Double(3.25))
        .with("brushScale", Value::Double(2.0))
        .with("microBrush", Value::Double(7.5))
        .with("LghD", Value::Integer(45))
        .with("specularity", Value::Double(2.5))
}

fn item(fltr: Descriptor) -> Descriptor {
    let mut item = item_for_filter(&oil_paint(json!({}))).unwrap();
    set(&mut item, "Fltr", Value::Descriptor(fltr));
    item
}

#[test]
fn oil_paint_survives_a_psd_save_and_reopen_without_a_warning() {
    let filter = oil_paint(changed());
    let mut doc = Document::new("paint", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(doc.pixel_format());
    pixels.fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("red", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "red.pcraft".into(), bytes: Arc::new(bytes) };
    let mut smart = SmartObject::new(source, Affine::IDENTITY, Some(pixels));
    smart.smart_filters.push(filter.clone());
    doc.layers[0] = Layer::new("paint", LayerContent::Smart(smart));
    let saved = crate::export(&doc, "psd", &crate::ExportOptions::default()).unwrap();
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    let opened = crate::import("paint.psd", &saved.bytes).unwrap();
    let LayerContent::Smart(back) = &opened.document.layers[0].content else { panic!("lost smart object") };
    assert_eq!(back.smart_filters, [filter]);
}

#[test]
fn oil_paint_is_written_with_id_875_and_the_seven_settings() {
    let written = item_for_filter(&oil_paint(changed())).unwrap();
    assert_eq!(written.get("filterID"), Some(&Value::Integer(875)));
    assert_eq!(text_of(&written, "Nm  ").as_deref(), Some("Oil Paint..."));
    assert_eq!(get_desc(&written, "Fltr"), Some(&settings()));
    // The command's defaults for what the filter leaves out; a fractional angle is written whole.
    let defaults = item_for_filter(&oil_paint(json!({"angle": 12.6}))).unwrap();
    let back = filter_from_item(&defaults);
    assert_eq!(back.params, json!({"stylization": 4.0, "cleanliness": 5.0, "scale": 1.0, "bristleDetail": 5.0, "lighting": true, "angle": 13, "shine": 1.0}));
}

#[test]
fn a_photoshop_oil_paint_opens_as_an_editable_filter() {
    let original = item(settings());
    assert_eq!(filter_from_item(&Descriptor::from_bytes(&original.to_bytes()).unwrap()), oil_paint(changed()));
}

#[test]
fn oil_paint_settings_photocraft_does_not_take_keep_the_entry_verbatim() {
    let mut missing = settings();
    missing.items.retain(|(k, _)| !k.is("microBrush"));
    for fltr in [
        missing,
        settings().with("extra", Value::Boolean(true)),
        settings().with("stylization", Value::Double(6.5)),
        Descriptor { items: settings().items.into_iter().map(|(k, v)| if k.is("LghD") { (k, Value::Double(45.0)) } else { (k, v) }).collect(), ..settings() },
        Descriptor {
            items: settings().items.into_iter().map(|(k, v)| if k.is("lightingOn") { (k, Value::Integer(1)) } else { (k, v) }).collect(),
            ..settings()
        },
        Descriptor {
            items: settings().items.into_iter().map(|(k, v)| if k.is("brushScale") { (k, unit(b"#Prc", 2.0)) } else { (k, v) }).collect(),
            ..settings()
        },
        Descriptor {
            items: settings().items.into_iter().map(|(k, v)| if k.is("specularity") { (k, Value::Double(11.0)) } else { (k, v) }).collect(),
            ..settings()
        },
        Descriptor { items: settings().items.into_iter().map(|(k, v)| if k.is("LghD") { (k, Value::Integer(181)) } else { (k, v) }).collect(), ..settings() },
        Descriptor {
            items: settings().items.into_iter().map(|(k, v)| if k.is("cleanliness") { (k, Value::Double(f64::NAN)) } else { (k, v) }).collect(),
            ..settings()
        },
    ] {
        let original = item(fltr.clone());
        let filter = filter_from_item(&original);
        assert_eq!(filter.command, UNSUPPORTED_FILTER, "{fltr:?}");
        assert_eq!(item_for_filter(&filter).unwrap().to_bytes(), original.to_bytes(), "kept as it was: {fltr:?}");
    }
}
