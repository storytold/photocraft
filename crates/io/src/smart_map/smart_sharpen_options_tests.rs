//! Smart Sharpen's Shadows / Highlights fades (#32022) and its older variant, Use Legacy with More Accurate (#32024),
//! in PSD smart filters: entries that use them open as editable filters and are written back with the same values, in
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

/// The entry of the reference application: the filter's descriptor in a `filterFX` item.
fn item(fltr: Descriptor) -> Descriptor {
    Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("Smart Sharpen...")))
        .with("blendOptions", blend_options(&smart_sharpen(json!({}))))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("FrgC", rgbc(0.0))
        .with("BckC", rgbc(255.0))
        .with("Fltr", Value::Descriptor(fltr))
        .with("filterID", Value::Integer(1131))
}

fn tones(amount: f64, width: f64, radius: i32) -> Value {
    Value::Descriptor(
        Descriptor::new("adaptCorrectTones").with("Amnt", unit(b"#Prc", amount)).with("Wdth", unit(b"#Prc", width)).with("Rds ", Value::Integer(radius)),
    )
}

/// The newer filter's entry.
fn newer(blur: &str) -> Descriptor {
    Descriptor::new("smartSharpen")
        .with("useLegacy", Value::Boolean(false))
        .with("Amnt", unit(b"#Prc", 150.0))
        .with("Rds ", unit(b"#Pxl", 2.5))
        .with("noiseReduction", unit(b"#Prc", 20.0))
        .with("blur", enumv("blurType", blur))
}

/// The older filter's entry: More Accurate in the place of the noise reduction.
fn older(blur: &str, more_accurate: bool) -> Descriptor {
    Descriptor::new("smartSharpen")
        .with("useLegacy", Value::Boolean(true))
        .with("Amnt", unit(b"#Prc", 150.0))
        .with("Rds ", unit(b"#Pxl", 2.5))
        .with("moreAccurate", Value::Boolean(more_accurate))
        .with("blur", enumv("blurType", blur))
}

/// Opens the entry as an editable Smart Sharpen and writes it back byte for byte.
fn opens_and_writes_back(fltr: Descriptor) -> J {
    let item = item(fltr);
    let opened = filter_from_item(&Descriptor::from_bytes(&item.to_bytes()).unwrap());
    assert_eq!(opened.command, COMMAND, "{:?}", get_desc(&item, "Fltr"));
    assert_eq!(item_for_filter(&opened).unwrap().to_bytes(), item.to_bytes(), "{}", opened.params);
    assert_eq!(through_a_psd(SampleType::U8, std::slice::from_ref(&opened)), std::slice::from_ref(&opened));
    opened.params
}

#[test]
fn fades_survive_a_psd_round_trip_at_every_depth() {
    let fades = json!({"shadowFade": 35.0, "shadowWidth": 80.0, "shadowRadius": 7, "highlightFade": 100.0, "highlightWidth": 0.0, "highlightRadius": 100});
    let with = |base: J| {
        let mut p = base;
        p.as_object_mut().unwrap().extend(fades.as_object().unwrap().clone());
        smart_sharpen(p)
    };
    let filters = [
        with(json!({"amount": 200.0, "radius": 1.0, "reduceNoise": 10.0, "remove": "lensBlur"})),
        with(json!({"amount": 80.0, "radius": 1.5, "reduceNoise": 0.0, "remove": "motionBlur", "angle": 30})),
        with(json!({"amount": 120.0, "radius": 2.5, "reduceNoise": 5.0})),
        // One half alone.
        smart_sharpen(json!({"amount": 120.0, "radius": 2.5, "reduceNoise": 5.0, "highlightFade": 60.0, "highlightWidth": 50.0, "highlightRadius": 1})),
        // And none, as before.
        smart_sharpen(json!({"amount": 120.0, "radius": 2.5, "reduceNoise": 5.0, "remove": "lensBlur"})),
    ];
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let back = through_a_psd(depth, &filters);
        assert_eq!(back, filters, "{depth:?}");
        assert_eq!(through_a_psd(depth, &back), filters, "{depth:?}, saved twice");
    }
}

#[test]
fn the_older_variant_survives_a_psd_round_trip_at_every_depth() {
    let filters = [
        smart_sharpen(json!({"amount": 200.0, "radius": 1.0, "remove": "lensBlur", "useLegacy": true, "moreAccurate": false})),
        smart_sharpen(json!({"amount": 200.0, "radius": 1.0, "remove": "lensBlur", "useLegacy": true, "moreAccurate": true})),
        smart_sharpen(json!({"amount": 80.0, "radius": 1.5, "useLegacy": true, "moreAccurate": false})),
        smart_sharpen(json!({"amount": 80.0, "radius": 1.5, "remove": "motionBlur", "angle": -45, "useLegacy": true, "moreAccurate": true})),
        // With a noise reduction it does not use, and with fades.
        smart_sharpen(json!({"amount": 80.0, "radius": 1.5, "reduceNoise": 30.0, "remove": "lensBlur", "useLegacy": true, "moreAccurate": true})),
        smart_sharpen(json!({
            "amount": 80.0, "radius": 1.5, "remove": "lensBlur", "useLegacy": true, "moreAccurate": false,
            "shadowFade": 10.0, "shadowWidth": 20.0, "shadowRadius": 30
        })),
    ];
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let back = through_a_psd(depth, &filters);
        assert_eq!(back, filters, "{depth:?}");
        assert_eq!(through_a_psd(depth, &back), filters, "{depth:?}, saved twice");
    }
}

/// Entries of the reference application's shape open as editable filters with the same values and are written back
/// byte for byte.
#[test]
fn entries_with_fades_or_the_older_variant_open_and_write_back() {
    let faded = opens_and_writes_back(newer("lensBlur").with("sdwM", tones(35.0, 80.0, 7)).with("hglM", tones(100.0, 0.0, 100)));
    assert_eq!(
        faded,
        json!({
            "amount": 150.0, "radius": 2.5, "reduceNoise": 20.0, "remove": "lensBlur",
            "shadowFade": 35.0, "shadowWidth": 80.0, "shadowRadius": 7, "highlightFade": 100.0, "highlightWidth": 0.0, "highlightRadius": 100
        })
    );
    // The section untouched: both halves at their start values.
    let untouched = opens_and_writes_back(newer("GsnB").with("sdwM", tones(0.0, 50.0, 1)).with("hglM", tones(0.0, 50.0, 1)));
    assert_eq!((&untouched["shadowFade"], &untouched["highlightWidth"], &untouched["highlightRadius"]), (&json!(0.0), &json!(50.0), &json!(1)));
    assert!(untouched.get("remove").is_none(), "a Gaussian entry keeps its params: {untouched}");
    opens_and_writes_back(newer("MtnB").with("Angl", Value::Integer(30)).with("hglM", tones(60.0, 50.0, 1)));

    for more_accurate in [false, true] {
        let lens = opens_and_writes_back(older("lensBlur", more_accurate));
        assert_eq!(lens, json!({"amount": 150.0, "radius": 2.5, "remove": "lensBlur", "useLegacy": true, "moreAccurate": more_accurate}));
        let gaussian = opens_and_writes_back(older("GsnB", more_accurate));
        assert_eq!(gaussian, json!({"amount": 150.0, "radius": 2.5, "useLegacy": true, "moreAccurate": more_accurate}));
        opens_and_writes_back(older("MtnB", more_accurate).with("Angl", Value::Integer(-45)));
        opens_and_writes_back(older("lensBlur", more_accurate).with("sdwM", tones(10.0, 20.0, 30)).with("hglM", tones(40.0, 50.0, 60)));
    }
    // An older entry with a noise reduction, and one without More Accurate, keep what they have.
    let mut with_noise = newer("lensBlur");
    for (k, v) in &mut with_noise.items {
        if k.is("useLegacy") {
            *v = Value::Boolean(true);
        }
    }
    let params = opens_and_writes_back(with_noise);
    assert_eq!(params, json!({"amount": 150.0, "radius": 2.5, "reduceNoise": 20.0, "remove": "lensBlur", "useLegacy": true}));
}

/// What the dialog's fields cannot hold, or an object of another shape, keeps the whole entry verbatim.
#[test]
fn fades_the_fields_cannot_hold_stay_verbatim() {
    let part = |key: &str, value: Value| Value::Descriptor(Descriptor::new("adaptCorrectTones").with(key, value));
    let cases = vec![
        newer("lensBlur").with("sdwM", tones(101.0, 50.0, 1)),
        newer("lensBlur").with("sdwM", tones(-0.5, 50.0, 1)),
        newer("lensBlur").with("sdwM", tones(f64::NAN, 50.0, 1)),
        newer("lensBlur").with("hglM", tones(0.0, 100.5, 1)),
        newer("lensBlur").with("hglM", tones(0.0, 50.0, 0)),
        newer("lensBlur").with("hglM", tones(0.0, 50.0, 101)),
        newer("lensBlur").with("sdwM", Value::Integer(1)),
        newer("lensBlur").with("sdwM", part("Amnt", unit(b"#Prc", 10.0))),
        newer("lensBlur").with("sdwM", Value::Descriptor(Descriptor::new("adaptCorrectTones"))),
        newer("lensBlur").with(
            "sdwM",
            Value::Descriptor(
                Descriptor::new("adaptCorrect").with("Amnt", unit(b"#Prc", 1.0)).with("Wdth", unit(b"#Prc", 50.0)).with("Rds ", Value::Integer(1)),
            ),
        ),
        newer("lensBlur").with(
            "sdwM",
            Value::Descriptor(
                Descriptor::new("adaptCorrectTones").with("Amnt", Value::Double(1.0)).with("Wdth", unit(b"#Prc", 50.0)).with("Rds ", Value::Integer(1)),
            ),
        ),
        newer("lensBlur").with(
            "sdwM",
            Value::Descriptor(
                Descriptor::new("adaptCorrectTones").with("Amnt", unit(b"#Prc", 1.0)).with("Wdth", unit(b"#Prc", 50.0)).with("Rds ", unit(b"#Pxl", 1.0)),
            ),
        ),
        newer("lensBlur").with("shadowMode", tones(10.0, 50.0, 1)),
        // More Accurate belongs to the older filter, as a boolean.
        newer("lensBlur").with("moreAccurate", Value::Boolean(true)),
        {
            let mut d = older("lensBlur", false);
            for (k, v) in &mut d.items {
                if k.is("moreAccurate") {
                    *v = Value::Integer(1);
                }
            }
            d
        },
    ];
    for fltr in cases {
        let item = item(fltr);
        let f = filter_from_item(&Descriptor::from_bytes(&item.to_bytes()).unwrap());
        assert_eq!(f.command, UNSUPPORTED_FILTER, "{:?}", get_desc(&item, "Fltr"));
        assert_eq!(item_for_filter(&f).unwrap().to_bytes(), item.to_bytes());
    }
}

/// Params beyond the fields' ranges are written as the engine renders them: clamped, a part of a half filled with the
/// start values.
#[test]
fn params_are_written_as_the_engine_reads_them() {
    let written = |params: J| {
        let item = item_for_filter(&smart_sharpen(params)).unwrap();
        get_desc(&item, "Fltr").cloned().expect("Smart Sharpen is written with its settings")
    };
    let d = written(json!({"shadowFade": 250, "highlightRadius": 0.2}));
    assert_eq!(d.get("sdwM"), Some(&tones(100.0, 50.0, 1)));
    assert_eq!(d.get("hglM"), Some(&tones(0.0, 50.0, 1)));
    let d = written(json!({"amount": 100}));
    assert!(d.get("sdwM").is_none() && d.get("hglM").is_none() && d.get("moreAccurate").is_none());
    assert_eq!(d.get("useLegacy"), Some(&Value::Boolean(false)));
    // The newer filter has no More Accurate, the older one no noise reduction unless it was given one.
    let d = written(json!({"moreAccurate": true}));
    assert!(d.get("moreAccurate").is_none() && d.get("noiseReduction").is_some());
    let d = written(json!({"useLegacy": true, "moreAccurate": true}));
    assert_eq!(d.get("moreAccurate"), Some(&Value::Boolean(true)));
    assert!(d.get("noiseReduction").is_none());
    // A `useLegacy` that is no boolean renders as the newer filter and is written as it.
    assert_eq!(written(json!({"useLegacy": "yes"})).get("useLegacy"), Some(&Value::Boolean(false)));
}
