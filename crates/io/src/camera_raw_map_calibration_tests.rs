use std::sync::Arc;

use photocraft_algo::camera_raw::{CameraRaw, StoredVignetteStyle};
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, SmartFilter, SmartObject, SmartSource};
use photocraft_geom::{Affine, Size};
use photocraft_raster::Surface;
use serde_json::json;

use super::*;
use crate::smart_map::{UNSUPPORTED_FILTER, filter_from_item, item_for_filter};

fn base_camera_raw_item() -> Descriptor {
    let d = Descriptor::new(CLASS)
        .with("CrVe", Value::Text(UnicodeString::new_nul("18.4")))
        .with("PrVN", Value::Integer(6))
        .with("PrVe", Value::Integer(251_920_384));
    let f = SmartFilter { command: COMMAND.into(), params: J::Null, blend: BlendMode::Normal, opacity: 1.0, visible: true };
    Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("Camera Raw Filter")))
        .with("blendOptions", blend_options(&f))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("FrgC", rgbc(0.0))
        .with("BckC", rgbc(255.0))
        .with("Fltr", Value::Descriptor(d))
        .with("filterID", Value::Integer(FILTER_ID))
}

fn calibration_and_vignette_item(style_code: i32) -> Descriptor {
    let mut item = base_camera_raw_item();
    let mut d = get_desc(&item, "Fltr").unwrap().clone();
    for (key, value) in
        [("BlkB", -18), ("RHue", 14), ("RSat", -22), ("GHue", -9), ("GSat", 31), ("BHue", 25), ("BSat", -15), ("PCVA", -30), ("PCVH", 42), ("PCVS", style_code)]
    {
        set(&mut d, key, Value::Integer(value));
    }
    set(&mut item, "Fltr", Value::Descriptor(d));
    item
}

fn smart_doc_with_filter(filter: SmartFilter) -> Document {
    let size = Size::new(2, 2);
    let mut source = Document::new("contents", size, ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(source.pixel_format());
    pixels.fill_rect(source.bounds(), &[0.3, 0.5, 0.7, 1.0]);
    source.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = Arc::new(photocraft_format::save_to_bytes(&source, &Default::default()).unwrap());
    let mut smart = SmartObject::new(SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes }, Affine::IDENTITY, Some(pixels));
    smart.smart_filters.push(filter);
    let mut doc = Document::new("calibration-psd", size, ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("calibrated", LayerContent::Smart(smart)));
    doc
}

#[test]
fn psd_with_calibration_and_vignette_style_opens_editable_and_roundtrips() {
    for (code, expected_style, expected_name) in [
        (1, StoredVignetteStyle::HighlightPriority, "highlightPriority"),
        (2, StoredVignetteStyle::ColorPriority, "colorPriority"),
        (3, StoredVignetteStyle::PaintOverlay, "paintOverlay"),
    ] {
        let source = calibration_and_vignette_item(code);
        let imported = filter_from_item(&source);
        assert_eq!(imported.command, COMMAND, "style code {code} must open editable");
        let parsed: CameraRaw = serde_json::from_value(imported.params.clone()).unwrap();
        assert_eq!(parsed.shadow_tint, -18.0);
        assert_eq!(parsed.calibration_hue, [14.0, -9.0, 25.0]);
        assert_eq!(parsed.calibration_sat, [-22.0, 31.0, -15.0]);
        assert_eq!(parsed.vignette_amount, -30.0);
        assert_eq!(parsed.vignette_highlights, 42.0);
        assert_eq!(parsed.vignette_style, expected_style);
        assert_eq!(imported.params["vignetteStyle"], json!(expected_name));

        // Full layered PSD save and reopen preserves exact values and reference descriptor keys.
        let doc = smart_doc_with_filter(imported);
        let saved = crate::export(&doc, "psd", &Default::default()).unwrap();
        let reopened = crate::import("calibrated.psd", &saved.bytes).unwrap().document;
        let layer = reopened.layers.iter().find(|l| l.name == "calibrated").unwrap();
        let LayerContent::Smart(smart) = &layer.content else {
            panic!("expected smart object after PSD reopen");
        };
        let [filter] = smart.smart_filters.as_slice() else {
            panic!("expected single Camera Raw smart filter");
        };
        assert_eq!(filter.command, COMMAND, "style code {code} must stay editable after reopen");
        let reopened_settings: CameraRaw = serde_json::from_value(filter.params.clone()).unwrap();
        assert_eq!(reopened_settings.shadow_tint, -18.0);
        assert_eq!(reopened_settings.calibration_hue, [14.0, -9.0, 25.0]);
        assert_eq!(reopened_settings.calibration_sat, [-22.0, 31.0, -15.0]);
        assert_eq!(reopened_settings.vignette_highlights, 42.0);
        assert_eq!(reopened_settings.vignette_style, expected_style);

        let exported_item = item_for_filter(filter).unwrap();
        assert_eq!(get_desc(&exported_item, "Fltr"), get_desc(&source, "Fltr"), "descriptor must match reference format for style {code}");
    }
}

#[test]
fn new_camera_raw_filter_writes_reference_calibration_and_vignette_keys() {
    let mut params = default_params().unwrap();
    params["shadowTint"] = json!(-12.0);
    params["calibrationHue"] = json!([10.0, -20.0, 30.0]);
    params["calibrationSat"] = json!([-5.0, 15.0, -25.0]);
    params["vignetteHighlights"] = json!(65.0);
    params["vignetteStyle"] = json!("paintOverlay");

    let filter = SmartFilter { command: COMMAND.into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let item = item_for_filter(&filter).unwrap();
    let fltr = get_desc(&item, "Fltr").unwrap();
    assert_eq!(fltr.get("BlkB"), Some(&Value::Integer(-12)));
    assert_eq!(fltr.get("RHue"), Some(&Value::Integer(10)));
    assert_eq!(fltr.get("GHue"), Some(&Value::Integer(-20)));
    assert_eq!(fltr.get("BHue"), Some(&Value::Integer(30)));
    assert_eq!(fltr.get("RSat"), Some(&Value::Integer(-5)));
    assert_eq!(fltr.get("GSat"), Some(&Value::Integer(15)));
    assert_eq!(fltr.get("BSat"), Some(&Value::Integer(-25)));
    assert_eq!(fltr.get("PCVH"), Some(&Value::Integer(65)));
    assert_eq!(fltr.get("PCVS"), Some(&Value::Integer(3)));

    let back = filter_from_item(&Descriptor::from_bytes(&item.to_bytes()).unwrap());
    assert_eq!(back.command, COMMAND);
    let parsed: CameraRaw = serde_json::from_value(back.params).unwrap();
    assert_eq!(parsed.shadow_tint, -12.0);
    assert_eq!(parsed.calibration_hue, [10.0, -20.0, 30.0]);
    assert_eq!(parsed.calibration_sat, [-5.0, 15.0, -25.0]);
    assert_eq!(parsed.vignette_highlights, 65.0);
    assert_eq!(parsed.vignette_style, StoredVignetteStyle::PaintOverlay);
}

#[test]
fn editing_calibration_or_vignette_patches_only_changed_descriptor_keys() {
    let source = calibration_and_vignette_item(2);
    let mut filter = filter_from_item(&source);
    assert_eq!(filter.command, COMMAND);
    filter.params["shadowTint"] = json!(7.0);
    filter.params["calibrationHue"][1] = json!(11.0);
    filter.params["calibrationSat"][2] = json!(19.0);
    filter.params["vignetteHighlights"] = json!(80.0);
    filter.params["vignetteStyle"] = json!("highlightPriority");

    let edited = item_for_filter(&filter).unwrap();
    let mut expected = get_desc(&source, "Fltr").unwrap().clone();
    set(&mut expected, "BlkB", Value::Integer(7));
    set(&mut expected, "GHue", Value::Integer(11));
    set(&mut expected, "BSat", Value::Integer(19));
    set(&mut expected, "PCVH", Value::Integer(80));
    set(&mut expected, "PCVS", Value::Integer(1));
    assert_eq!(get_desc(&edited, "Fltr"), Some(&expected));
}

#[test]
fn unknown_or_invalid_calibration_and_vignette_settings_stay_opaque_and_untouched() {
    for (label, key, value) in [
        ("unknown key alongside calibration", "PerV", Value::Integer(10)),
        ("invalid PCVS code 0", "PCVS", Value::Integer(0)),
        ("invalid PCVS code 4", "PCVS", Value::Integer(4)),
        ("non-integer PCVS", "PCVS", Value::Double(2.0)),
        ("negative PCVH", "PCVH", Value::Integer(-1)),
        ("PCVH above 100", "PCVH", Value::Integer(101)),
        ("RHue above 100", "RHue", Value::Integer(101)),
        ("BlkB below -100", "BlkB", Value::Integer(-101)),
        ("non-integer calibration", "GSat", Value::Text(UnicodeString::new("high"))),
    ] {
        let mut item = calibration_and_vignette_item(2);
        let mut d = get_desc(&item, "Fltr").unwrap().clone();
        set(&mut d, key, value);
        set(&mut item, "Fltr", Value::Descriptor(d));

        let filter = filter_from_item(&item);
        assert_eq!(filter.command, UNSUPPORTED_FILTER, "{label}");
        assert_eq!(item_for_filter(&filter).unwrap(), item, "{label} must round-trip untouched");
    }
}

#[test]
fn invalid_calibration_and_vignette_exports_report_errors() {
    for params in [
        json!({"vignetteStyle": "unknownStyle"}),
        json!({"vignetteStyle": 2}),
        json!({"vignetteHighlights": -1}),
        json!({"vignetteHighlights": 101}),
        json!({"shadowTint": -101}),
        json!({"shadowTint": 101}),
        json!({"calibrationHue": [101, 0, 0]}),
        json!({"calibrationSat": [0, -101, 0]}),
        json!({"calibrationHue": [1, 2]}),
    ] {
        assert!(export_item(&params).is_err(), "expected error for {params}");
    }
}
