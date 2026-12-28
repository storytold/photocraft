use photocraft_doc::{Color, ColorMode, Layer, SampleType, Size};
use serde_json::json;

use super::{Document, stats_pixels};

fn source_document() -> (Document, photocraft_doc::LayerId) {
    let mut doc = Document::with_background("Source", Size::new(2, 1), ColorMode::Rgb, SampleType::U8, Color::rgb(0.0, 0.0, 1.0));
    let mut layer = Layer::raster("Hidden source", doc.pixel_format());
    let red = photocraft_raster::from_rgba(&doc.pixel_format(), [1.0, 0.0, 0.0, 1.0]);
    layer.surface_mut().unwrap().write_region(doc.bounds(), &red.repeat(2));
    layer.visible = false;
    let id = layer.id;
    doc.layers.push(layer);
    (doc, id)
}

fn matched(doc: Document, layer: Option<photocraft_doc::LayerId>) -> Vec<[f32; 4]> {
    let mut session = crate::session();
    let index = session.add_document(doc, None);
    let source_before = session.documents()[index].doc.clone();
    session.add_document(Document::with_background("Target", Size::new(2, 1), ColorMode::Rgb, SampleType::U8, Color::rgb(0.5, 0.5, 0.5)), None);
    let mut params = json!({"source": index});
    if let Some(layer) = layer {
        params["sourceLayer"] = json!(layer.0);
    }
    session.execute("image.adjustments.matchColor", params).unwrap();
    assert_eq!(session.documents()[index].doc, source_before, "only the target document can change");
    photocraft_compose::flatten(&session.active().unwrap().doc).into_px()
}

#[test]
fn explicit_hidden_raster_matches_visible_source_and_merged_ignores_it() {
    let (source, id) = source_document();
    let hidden = matched(source.clone(), Some(id));
    let merged = matched(source.clone(), None);
    let mut without_hidden = source.clone();
    without_hidden.layers.pop();

    let mut visible = source;
    visible.layer_mut(id).unwrap().visible = true;
    assert_eq!(hidden, matched(visible, Some(id)));
    assert_eq!(merged, matched(without_hidden, None));
    assert_ne!(hidden, merged, "Merged samples the blue background, not the selected red layer");
}

#[test]
fn a_hidden_group_still_excludes_its_hidden_child_as_a_source() {
    let (mut doc, id) = source_document();
    let child = doc.layers.pop().unwrap();
    let mut group = Layer::group("Hidden group", vec![child]);
    group.visible = false;
    doc.layers.push(group);
    let (source, _) = stats_pixels(&doc, Some(id.0), false).unwrap();
    assert_eq!(source.len(), 2);
    assert!(source.iter().all(|pixel| pixel[3] == 0.0));
}

/// A 32-bit document holds linear light: a layer's colours are read as the canvas shows them.
#[test]
fn a_32_bit_group_is_read_with_the_dehaze_the_canvas_shows() {
    let mut doc = Document::new("Source", Size::new(2, 1), ColorMode::Rgb, SampleType::F32);
    let mut photo = Layer::raster("photo", doc.pixel_format());
    photo.surface_mut().unwrap().write_region(doc.bounds(), &[1.0, 1.0, 1.0, 1.0, 0.2, 0.2, 0.2, 1.0]);
    let dehaze = photocraft_doc::Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 };
    let group = Layer::group("group", vec![photo, Layer::new("dehaze", photocraft_doc::LayerContent::Adjustment(dehaze))]);
    let id = group.id;
    doc.layers.push(group);
    let (read, _) = stats_pixels(&doc, Some(id.0), false).unwrap();
    let shown = photocraft_compose::flatten(&doc).into_px();
    assert!(shown[1][0] < 0.19, "dehazed: {shown:?}");
    assert!((read[1][0] - shown[1][0]).abs() < 1e-3, "{read:?}, shown {shown:?}");
}
