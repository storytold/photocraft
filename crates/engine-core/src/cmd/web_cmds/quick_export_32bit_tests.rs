use photocraft_codecs::{ChannelLayout, Image, SampleType};
use photocraft_doc::Layer;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn document(depth: u32, background: &str, alpha: f32) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 4, "height": 1, "depth": depth, "background": background, "profile": "none"})).unwrap();
    session
        .edit("Paint samples", |doc, _| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Samples", fmt);
            let surface = layer.surface_mut().unwrap();
            for (x, rgb) in [(0, [200_u8, 30, 30]), (1, [30, 30, 200]), (2, [0, 0, 0])] {
                let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
                surface.fill_rect(Rect::new(x, 0, x + 1, 1), &photocraft_raster::from_rgba(&fmt, [r, g, b, alpha]));
            }
            doc.insert_above(None, layer);
            Ok(())
        })
        .unwrap();
    assert!(session.active().unwrap().doc.icc_profile.is_none());
    session
}

fn export_png(session: &mut Session, convert_to_srgb: bool) -> Image {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quick.png");
    session.execute("file.export.exportPreferences", json!({"convertToSrgb": convert_to_srgb})).unwrap();
    let active = session.active().unwrap();
    let (document, history, dirty) = (active.doc.clone(), active.history.past_len(), active.is_dirty());
    session.execute("file.export.quickExport", json!({"path": path.to_str().unwrap()})).unwrap();
    let active = session.active().unwrap();
    assert_eq!(active.doc, document);
    assert_eq!(active.history.past_len(), history);
    assert_eq!(active.is_dirty(), dirty);
    let encoded = photocraft_codecs::decode(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(encoded.sample_type(), SampleType::U8);
    encoded
}

#[test]
fn rgb_png_encodes_linear_samples_only_at_32_bits() {
    for (depth, high, low) in [(8, 200, 30), (16, 200, 30), (32, 229, 96)] {
        let image = export_png(&mut document(depth, "white", 1.0), true);
        assert_eq!(image.layout(), ChannelLayout::Rgb, "{depth} bits");
        assert_eq!(image.data(), &[high, low, low, low, low, high, 0, 0, 0, 255, 255, 255], "{depth} bits");
    }
}

#[test]
fn png_keeps_alpha_and_respects_profile_and_conversion_preferences() {
    let image = export_png(&mut document(32, "transparent", 0.5), true);
    assert_eq!(image.layout(), ChannelLayout::Rgba);
    assert_eq!(&image.data()[..8], &[229, 96, 96, 128, 96, 96, 229, 128]);

    let image = export_png(&mut document(32, "white", 1.0), false);
    assert_eq!(&image.data()[..6], &[200, 30, 30, 30, 30, 200]);

    let mut tagged = document(32, "white", 1.0);
    tagged.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    assert!(tagged.active().unwrap().doc.icc_profile.is_some());
    let image = export_png(&mut tagged, true);
    assert_eq!(&image.data()[..6], &[200, 30, 30, 30, 30, 200]);
}
