//! Smart Sharpen's Remove in PSD smart filters (#32018): Lens Blur and Motion Blur, with its angle, are saved in the
//! shape measured for `smartSharpen` (see `import.rs`) and open as editable filters with the same settings, in
//! documents of every depth.
use super::*;

const COMMAND: &str = "filter.sharpen.smartSharpen";

fn smart_sharpen(params: J) -> SmartFilter {
    SmartFilter { command: COMMAND.into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true }
}

/// The smart filters of a one-layer document after a save to PSD and a reopen.
fn through_a_psd(depth: SampleType, filters: &[SmartFilter]) -> Vec<SmartFilter> {
    use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
    use photocraft_geom::Size;
    use std::sync::Arc;

    let size = Size::new(4, 4);
    let mut contents = Document::new("contents", size, ColorMode::Rgb, depth);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.25, 0.5, 0.75, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = Arc::new(photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap());
    let mut smart = SmartObject::new(SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes }, Affine::IDENTITY, Some(pixels));
    smart.smart_filters.extend(filters.iter().cloned());
    let mut doc = Document::new("Smart Sharpen", size, ColorMode::Rgb, depth);
    doc.layers.push(Layer::new("sharpened", LayerContent::Smart(smart)));

    let out = crate::export(&doc, "psd", &Default::default()).unwrap();
    assert!(!out.warnings.iter().any(|w| w.contains("smart filter")), "{:?}", out.warnings);
    let back = crate::import("sharpened.psd", &out.bytes).unwrap().document;
    let LayerContent::Smart(smart) = &back.layers[0].content else { panic!("smart object lost") };
    smart.smart_filters.clone()
}

#[test]
fn lens_and_motion_blur_survive_a_psd_round_trip_at_every_depth() {
    let filters = [
        smart_sharpen(json!({"amount": 200.0, "radius": 1.0, "reduceNoise": 10.0, "remove": "lensBlur"})),
        smart_sharpen(json!({"amount": 80.0, "radius": 1.5, "reduceNoise": 0.0, "remove": "motionBlur", "angle": 30})),
        smart_sharpen(json!({"amount": 500.0, "radius": 64.0, "reduceNoise": 100.0, "remove": "motionBlur", "angle": -360})),
        smart_sharpen(json!({"amount": 120.0, "radius": 2.5, "reduceNoise": 5.0})),
    ];
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let back = through_a_psd(depth, &filters);
        assert_eq!(back, filters, "{depth:?}");
        // A second save writes what the first did.
        assert_eq!(through_a_psd(depth, &back), filters, "{depth:?}, saved twice");
    }
}

/// The entry the reference application writes for its own start values (Lens Blur, with `presetKind`) opens as an
/// editable Lens Blur filter and is written back as `lensBlur`, not as Gaussian Blur.
#[test]
fn the_reference_default_entry_opens_as_lens_blur() {
    let fltr = Descriptor::new("smartSharpen")
        .with("presetKind", enumv("presetKindType", "presetKindDefault"))
        .with("useLegacy", Value::Boolean(false))
        .with("Amnt", unit(b"#Prc", 200.0))
        .with("Rds ", unit(b"#Pxl", 1.0))
        .with("noiseReduction", unit(b"#Prc", 10.0))
        .with("blur", enumv("blurType", "lensBlur"));
    let item = Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("Smart Sharpen...")))
        .with("blendOptions", blend_options(&smart_sharpen(json!({}))))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("Fltr", Value::Descriptor(fltr))
        .with("filterID", Value::Integer(1131));
    let opened = filter_from_item(&Descriptor::from_bytes(&item.to_bytes()).unwrap());
    assert_eq!((opened.command.as_str(), &opened.params), (COMMAND, &json!({"amount": 200.0, "radius": 1.0, "reduceNoise": 10.0, "remove": "lensBlur"})));
    let written = item_for_filter(&opened).unwrap();
    let bytes = written.to_bytes();
    let code = b"\0\0\0\0blurenum\0\0\0\x08blurType\0\0\0\x08lensBlur";
    assert_eq!(bytes.windows(code.len()).filter(|w| w == code).count(), 1, "the blur is written as the string id `lensBlur`");
    assert_eq!(through_a_psd(SampleType::U8, std::slice::from_ref(&opened)), [opened]);
}
