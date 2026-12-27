//! NTSC Colors (#30258). Synthetic descriptors use the filter ID and settings flag reported in the issue.
use super::*;

const COMMAND: &str = "filter.video.ntscColors";
const FILTER_ID: i32 = 1_314_149_187;

#[test]
fn ntsc_colors_opens_by_id_and_saves_without_settings() {
    let item = Descriptor::new("filterFX").with("filterID", Value::Integer(FILTER_ID)).with("hasoptions", Value::Boolean(false));
    let filter = filter_from_item(&item);
    assert_eq!((filter.command.as_str(), &filter.params), (COMMAND, &json!({})));
    let saved = item_for_filter(&filter).unwrap();
    assert_eq!(saved.get("filterID"), Some(&Value::Integer(FILTER_ID)));
    assert_eq!(saved.get("Nm  "), Some(&Value::Text(UnicodeString::new_nul("NTSC Colors"))));
    assert_eq!(saved.get("hasoptions"), Some(&Value::Boolean(false)));
    assert_eq!(saved.get("Fltr"), None);
}

#[test]
fn ntsc_colors_with_unexpected_settings_stays_verbatim() {
    let filter = SmartFilter { command: COMMAND.into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true };
    let item = Descriptor::new("filterFX")
        .with("blendOptions", blend_options(&filter))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("filterID", Value::Integer(FILTER_ID));
    let with_settings = item.clone().with("Fltr", Value::Descriptor(Descriptor::new("NTSC").with("Amnt", Value::Integer(7))));
    // A flag that is not a Boolean cannot be told from "has settings", so it is kept too.
    let unreadable_flag = Descriptor::new("filterFX")
        .with("blendOptions", blend_options(&filter))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Integer(1))
        .with("filterID", Value::Integer(FILTER_ID));
    let extra = item_for_filter(&filter).unwrap().with("futureOption", Value::Integer(7));
    for item in [with_settings, item, unreadable_flag, extra] {
        let kept = filter_from_item(&item);
        assert_eq!(kept.command, UNSUPPORTED_FILTER);
        assert_eq!(item_for_filter(&kept).unwrap().to_bytes(), item.to_bytes());
    }
}

/// Entries of other writers differ from ours in what isn't a setting: a localized name, the colours in use when the filter was
/// applied, and colour records whose name is one NUL. They open as the filter, with their blending.
#[test]
fn ntsc_colors_of_other_writers_stays_editable() {
    let colour = |level: f64| {
        let Value::Descriptor(mut colour) = rgbc(level) else { panic!("a colour is a descriptor") };
        colour.name = UnicodeString::new_nul("");
        Value::Descriptor(colour)
    };
    let filter = SmartFilter { command: COMMAND.into(), params: json!({}), blend: BlendMode::Multiply, opacity: 0.75, visible: false };
    for (name, foreground, background) in [("NTSC Colors", colour(0.0), colour(255.0)), ("NTSC-Farben", colour(32.0), rgbc(192.0))] {
        let mut item = item_for_filter(&filter).unwrap();
        set(&mut item, "Nm  ", Value::Text(UnicodeString::new_nul(name)));
        set(&mut item, "FrgC", foreground);
        set(&mut item, "BckC", background);
        assert_eq!(filter_from_item(&Descriptor::from_bytes(&item.to_bytes()).unwrap()), filter, "{name}");
    }
}

#[test]
fn ntsc_colors_and_its_blending_survive_a_psd_round_trip() {
    use photocraft_doc::{Document, Layer, LayerContent, SmartSource};
    use photocraft_geom::Size;
    use std::sync::Arc;

    let size = Size::new(2, 2);
    let mut contents = Document::new("contents", size, ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(contents.pixel_format());
    pixels.fill_rect(contents.bounds(), &[0.25, 0.5, 0.75, 1.0]);
    contents.layers.push(Layer::new("pixels", LayerContent::Raster(pixels.clone())));
    let bytes = Arc::new(photocraft_format::save_to_bytes(&contents, &Default::default()).unwrap());
    let mut smart = SmartObject::new(SmartSource::Embedded { file_name: "contents.pcraft".into(), bytes }, Affine::IDENTITY, Some(pixels));
    let filter = SmartFilter { command: COMMAND.into(), params: json!({}), blend: BlendMode::Multiply, opacity: 0.75, visible: false };
    smart.smart_filters.push(filter.clone());
    let mut doc = Document::new("NTSC Colors", size, ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::new("video", LayerContent::Smart(smart)));

    let out = crate::export(&doc, "psd", &Default::default()).unwrap();
    assert!(!out.warnings.iter().any(|w| w.contains("smart filter")), "{:?}", out.warnings);
    let back = crate::import("video.psd", &out.bytes).unwrap().document;
    let LayerContent::Smart(smart) = &back.layers[0].content else { panic!("smart object lost") };
    assert_eq!(smart.smart_filters, [filter]);
}
