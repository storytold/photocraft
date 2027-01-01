//! De-Interlace smart filter in PSD (#27990). Synthetic descriptors use the filter ID and enum
//! codes reported in the issue.
use super::*;

const COMMAND: &str = "filter.video.deInterlace";
const FILTER_ID: i32 = 1_148_089_458;

fn deinterlace_item(fltr: Descriptor) -> Descriptor {
    let neutral = SmartFilter { command: COMMAND.into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("De-Interlace...")))
        .with("blendOptions", blend_options(&neutral))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("FrgC", rgbc(0.0))
        .with("BckC", rgbc(255.0))
        .with("Fltr", Value::Descriptor(fltr))
        .with("filterID", Value::Integer(FILTER_ID))
}

#[test]
fn deinterlace_opens_all_combinations_and_writes_measured_layout() {
    for (elim_code, elim_name) in [("ElmO", "oddFields"), ("ElmE", "evenFields")] {
        for (create_code, create_name) in [("CrtD", "duplication"), ("CrtI", "interpolation")] {
            let fltr = Descriptor::new("Dntr").with("IntE", enumv("IntE", elim_code)).with("IntC", enumv("IntC", create_code));
            let item = deinterlace_item(fltr);
            let filter = filter_from_item(&item);
            assert_eq!(filter.command, COMMAND);
            assert_eq!(filter.params, json!({"eliminate": elim_name, "createBy": create_name}));

            let saved = item_for_filter(&filter).unwrap();
            assert_eq!(saved.get("filterID"), Some(&Value::Integer(FILTER_ID)));
            assert_eq!(saved.get("Nm  "), Some(&Value::Text(UnicodeString::new_nul("De-Interlace..."))));
            assert_eq!(saved.get("hasoptions"), Some(&Value::Boolean(true)));
            let saved_fltr = get_desc(&saved, "Fltr").expect("Fltr descriptor");
            assert!(saved_fltr.class_id.is("Dntr"));
            assert_eq!(saved_fltr.get("IntE"), Some(&enumv("IntE", elim_code)));
            assert_eq!(saved_fltr.get("IntC"), Some(&enumv("IntC", create_code)));
        }
    }
}

#[test]
fn deinterlace_missing_or_unknown_settings_stay_verbatim() {
    let neutral = SmartFilter { command: COMMAND.into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let base_no_fltr = Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("De-Interlace...")))
        .with("blendOptions", blend_options(&neutral))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(false))
        .with("filterID", Value::Integer(FILTER_ID));
    let non_desc_fltr = base_no_fltr.clone().with("Fltr", Value::Integer(1));
    let missing_elim = deinterlace_item(Descriptor::new("Dntr").with("IntC", enumv("IntC", "CrtD")));
    let missing_create = deinterlace_item(Descriptor::new("Dntr").with("IntE", enumv("IntE", "ElmO")));
    let unknown_elim = deinterlace_item(Descriptor::new("Dntr").with("IntE", enumv("IntE", "ElmA")).with("IntC", enumv("IntC", "CrtI")));
    let unknown_create = deinterlace_item(Descriptor::new("Dntr").with("IntE", enumv("IntE", "ElmO")).with("IntC", enumv("IntC", "CrtX")));
    let wrong_elim_type = deinterlace_item(Descriptor::new("Dntr").with("IntE", enumv("IntC", "ElmO")).with("IntC", enumv("IntC", "CrtI")));
    let wrong_create_type = deinterlace_item(Descriptor::new("Dntr").with("IntE", enumv("IntE", "ElmO")).with("IntC", enumv("IntE", "CrtI")));
    let non_enum_elim = deinterlace_item(Descriptor::new("Dntr").with("IntE", Value::Integer(1)).with("IntC", enumv("IntC", "CrtI")));
    let extra_key = deinterlace_item(
        Descriptor::new("Dntr").with("IntE", enumv("IntE", "ElmO")).with("IntC", enumv("IntC", "CrtI")).with("futureOption", Value::Integer(7)),
    );
    let duplicate_key =
        deinterlace_item(Descriptor::new("Dntr").with("IntE", enumv("IntE", "ElmO")).with("IntE", enumv("IntE", "ElmE")).with("IntC", enumv("IntC", "CrtI")));

    for item in [
        base_no_fltr,
        non_desc_fltr,
        missing_elim,
        missing_create,
        unknown_elim,
        unknown_create,
        wrong_elim_type,
        wrong_create_type,
        non_enum_elim,
        extra_key,
        duplicate_key,
    ] {
        let kept = filter_from_item(&item);
        assert_eq!(kept.command, UNSUPPORTED_FILTER);
        assert_eq!(item_for_filter(&kept).unwrap().to_bytes(), item.to_bytes());
    }
}

#[test]
fn deinterlace_defaults_and_invalid_params_on_export() {
    let default_filter = SmartFilter { command: COMMAND.into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let saved = item_for_filter(&default_filter).unwrap();
    let fltr = get_desc(&saved, "Fltr").expect("Fltr descriptor");
    assert_eq!(fltr.get("IntE"), Some(&enumv("IntE", "ElmO")));
    assert_eq!(fltr.get("IntC"), Some(&enumv("IntC", "CrtI")));

    for bad_params in [
        json!({"eliminate": "allFields", "createBy": "interpolation"}),
        json!({"eliminate": "oddFields", "createBy": "average"}),
        json!({"eliminate": 1, "createBy": "interpolation"}),
        json!({"eliminate": "oddFields", "createBy": true}),
    ] {
        let bad = SmartFilter { command: COMMAND.into(), params: bad_params, blend: BlendMode::Normal, opacity: 1.0, visible: true };
        assert!(item_for_filter(&bad).is_err());
    }
}

#[test]
fn deinterlace_all_combinations_survive_psd_round_trip() {
    use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
    use photocraft_geom::Size;
    use std::sync::Arc;

    let size = Size::new(2, 2);
    let mut contents = Document::new("contents", size, ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.25, 0.5, 0.75, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = Arc::new(photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap());

    for (eliminate, create_by, blend, opacity, visible) in [
        ("evenFields", "duplication", BlendMode::Normal, 1.0, true),
        ("evenFields", "interpolation", BlendMode::Multiply, 0.75, false),
        ("oddFields", "duplication", BlendMode::Screen, 0.5, true),
        ("oddFields", "interpolation", BlendMode::Normal, 1.0, true),
    ] {
        let mut smart =
            SmartObject::new(SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes: Arc::clone(&bytes) }, Affine::IDENTITY, Some(pixels.clone()));
        let filter = SmartFilter { command: COMMAND.into(), params: json!({"eliminate": eliminate, "createBy": create_by}), blend, opacity, visible };
        smart.smart_filters.push(filter.clone());
        let mut doc = Document::new("De-Interlace", size, ColorMode::Rgb, SampleType::U8);
        doc.layers.push(Layer::new("video", LayerContent::Smart(smart)));

        let out = crate::export(&doc, "psd", &Default::default()).unwrap();
        assert!(!out.warnings.iter().any(|w| w.contains("smart filter")), "{:?}", out.warnings);
        let back = crate::import("video.psd", &out.bytes).unwrap().document;
        let LayerContent::Smart(smart) = &back.layers[0].content else { panic!("smart object lost") };
        assert_eq!(smart.smart_filters, [filter]);
    }
}
