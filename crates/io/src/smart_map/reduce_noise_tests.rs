//! Reduce Noise in PSD smart filters, in the form measured in #31788.
use super::*;
use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
use photocraft_geom::Size;
use std::sync::Arc;

fn reduce_noise(params: J) -> SmartFilter {
    SmartFilter { command: "filter.noise.reduceNoise".into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true }
}

/// A reference to one channel, as Photoshop writes `Chnl` (`class` and `kind` are `Chnl`).
fn channel_of(class: &str, kind: &str, code: &str) -> Value {
    let class = Class { name: UnicodeString::new_nul(""), class_id: Id::new(class) };
    Value::Reference(vec![ReferenceItem::Enumerated { class, type_id: Id::new(kind), value: Id::new(code) }])
}

fn entry(chnl: Value, amount: i32) -> Descriptor {
    Descriptor::new("channelDenoiseParams").with("Chnl", chnl).with("Amnt", Value::Integer(amount))
}

fn channel(code: &str, amount: i32, detail: Option<i32>) -> Value {
    let e = entry(channel_of("Chnl", "Chnl", code), amount);
    Value::Descriptor(match detail {
        Some(d) => e.with("EdgF", Value::Integer(d)),
        None => e,
    })
}

/// A `denoise` settings descriptor as Photoshop writes it.
fn denoise(channels: Vec<Value>) -> Descriptor {
    Descriptor::new("denoise")
        .with("channelDenoise", Value::List(channels))
        .with("ClNs", unit(b"#Prc", 20.0))
        .with("Shrp", unit(b"#Prc", 10.0))
        .with("removeJPEGArtifact", Value::Boolean(true))
        .with("preset", Value::Text(UnicodeString::new_nul("Default")))
}

/// A `filterFX` entry with `fltr` as its settings.
fn item(fltr: Descriptor) -> Descriptor {
    let mut item = item_for_filter(&reduce_noise(json!({}))).unwrap();
    set(&mut item, "Fltr", Value::Descriptor(fltr));
    item
}

fn settings(item: &Descriptor) -> &Descriptor {
    get_desc(item, "Fltr").expect("the entry has its settings")
}

#[test]
fn reduce_noise_survives_a_psd_save_and_reopen_without_a_warning() {
    let params = json!({"strength": 7, "preserveDetails": 30, "reduceColorNoise": 20.0, "sharpenDetails": 10.0, "removeJpegArtifact": true});
    let filter = reduce_noise(params);
    let mut doc = Document::new("noise", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(doc.pixel_format());
    pixels.fill_rect(doc.bounds(), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("red", LayerContent::Raster(pixels.clone())));
    let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "red.pcraft".into(), bytes: Arc::new(bytes) };
    let mut smart = SmartObject::new(source, Affine::IDENTITY, Some(pixels));
    smart.smart_filters.push(filter.clone());
    doc.layers[0] = Layer::new("noise", LayerContent::Smart(smart));
    let saved = crate::export(&doc, "psd", &crate::ExportOptions::default()).unwrap();
    assert!(saved.warnings.is_empty(), "{:?}", saved.warnings);
    let opened = crate::import("noise.psd", &saved.bytes).unwrap();
    let LayerContent::Smart(back) = &opened.document.layers[0].content else { panic!("lost smart object") };
    assert_eq!(back.smart_filters, [filter]);
}

#[test]
fn reduce_noise_is_written_in_the_measured_form() {
    let written = item_for_filter(&reduce_noise(
        json!({"strength": 7, "preserveDetails": 30, "reduceColorNoise": 20.0, "sharpenDetails": 10.0, "removeJpegArtifact": true}),
    ))
    .unwrap();
    assert_eq!(written.get("filterID"), Some(&Value::Integer(773)));
    assert_eq!(text_of(&written, "Nm  ").as_deref(), Some("Reduce Noise..."));
    assert_eq!(settings(&written), &denoise(vec![channel("Cmps", 7, Some(30))]));
    // Strength 0: the entry has no Preserve Details, and the reopened filter reduces nothing either.
    let zero = item_for_filter(&reduce_noise(json!({"strength": 0, "preserveDetails": 30}))).unwrap();
    assert_eq!(settings(&zero).get("channelDenoise"), Some(&Value::List(vec![channel("Cmps", 0, None)])));
    assert_eq!(filter_from_item(&zero).params["strength"], json!(0));
    // Fractional values are written as the nearest whole number.
    let fractional = item_for_filter(&reduce_noise(json!({"strength": 6.6, "preserveDetails": 29.5}))).unwrap();
    assert_eq!(settings(&fractional).get("channelDenoise"), Some(&Value::List(vec![channel("Cmps", 7, Some(30))])));
}

#[test]
fn a_photoshop_reduce_noise_opens_as_an_editable_filter() {
    let want = reduce_noise(json!({"strength": 7, "preserveDetails": 30, "reduceColorNoise": 20.0, "sharpenDetails": 10.0, "removeJpegArtifact": true}));
    // Red, green and blue at 0 render as no per-channel entry at all.
    let zeros = vec![channel("Cmps", 7, Some(30)), channel("Rd  ", 0, None), channel("Grn ", 0, None), channel("Bl  ", 0, None)];
    for channels in [vec![channel("Cmps", 7, Some(30))], zeros] {
        let original = item(denoise(channels));
        assert_eq!(filter_from_item(&Descriptor::from_bytes(&original.to_bytes()).unwrap()), want);
    }
    // Missing settings take Photoshop's scripting defaults.
    let bare = item(Descriptor::new("denoise").with("ClNs", unit(b"#Prc", 20.0)));
    assert_eq!(
        filter_from_item(&bare).params,
        json!({"strength": 6, "preserveDetails": 60, "reduceColorNoise": 20.0, "sharpenDetails": 25.0, "removeJpegArtifact": false})
    );
}

#[test]
fn reduce_noise_settings_photocraft_does_not_render_keep_the_entry_verbatim() {
    let composite = || channel("Cmps", 7, Some(30));
    let mut cases = vec![
        // Per-channel noise reduction (#30161).
        denoise(vec![composite(), channel("Rd  ", 5, Some(60))]),
        // Two composite entries.
        denoise(vec![composite(), composite()]),
        // Out of range, wrong types, unknown channel or key.
        denoise(vec![channel("Cmps", 11, Some(30))]),
        denoise(vec![channel("Cmps", 7, Some(101))]),
        denoise(vec![channel("Xxxx", 7, Some(30))]),
        denoise(vec![Value::Integer(7)]),
        // `Chnl` that is not a reference to one channel.
        denoise(vec![Value::Descriptor(entry(enumv("Chnl", "Cmps"), 7))]),
        denoise(vec![Value::Descriptor(entry(channel_of("Lyr ", "Chnl", "Cmps"), 7))]),
        denoise(vec![Value::Descriptor(entry(channel_of("Chnl", "Ordn", "Cmps"), 7))]),
        denoise(vec![Value::Descriptor(entry(Value::Reference(vec![]), 7))]),
        denoise(vec![composite()]).with("extra", Value::Boolean(true)),
        Descriptor::new("denoise").with("channelDenoise", Value::Integer(1)).with("ClNs", unit(b"#Prc", 20.0)),
        Descriptor::new("denoise").with("ClNs", unit(b"#Pxl", 20.0)),
        Descriptor::new("denoise").with("ClNs", unit(b"#Prc", 120.0)),
        Descriptor::new("denoise").with("ClNs", unit(b"#Prc", 20.0)).with("removeJPEGArtifact", Value::Integer(1)),
    ];
    // Reduce Color Noise is required.
    let mut no_colour = denoise(vec![composite()]);
    no_colour.items.retain(|(k, _)| !k.is("ClNs"));
    cases.push(no_colour);
    for fltr in cases {
        let original = item(fltr.clone());
        let filter = filter_from_item(&original);
        assert_eq!(filter.command, UNSUPPORTED_FILTER, "{fltr:?}");
        assert_eq!(item_for_filter(&filter).unwrap().to_bytes(), original.to_bytes(), "kept as it was: {fltr:?}");
    }
}

/// A setting of one channel is told and not dropped in silence; one without Strength does nothing and is no loss (#30161).
#[test]
fn a_channels_own_setting_is_not_lost_in_silence() {
    assert!(item_for_filter(&reduce_noise(json!({"strength": 2, "redStrength": 5}))).is_err_and(|e| e.contains("red")));
    assert!(item_for_filter(&reduce_noise(json!({"strength": 2, "redStrength": 0, "redPreserveDetails": 20}))).is_ok());
}
