//! A resaved PSD keeps each layer record's rect while the layer's pixels still fit inside it,
//! as Photoshop does, instead of cropping margins that are zero in every channel (#10809).

use craft_psd::testgen;
use craft_psd::{ChannelData, Compression, LayerRecord, PsdFile, Rect, TaggedBlock, Version};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerMask};
use photocraft_geom::{Rect as PixelRect, Size};
use photocraft_io::*;

/// A 3×3 pixel layer at x 1..4: an opaque centre pixel, margins zero in every channel.
fn margins_record() -> LayerRecord {
    let plane = |id: i16| {
        let mut p = vec![0u8; 9];
        p[4] = if id == -1 { 255 } else { 200 };
        ChannelData::new(id, Some(Compression::Raw), p)
    };
    LayerRecord {
        name: b"Margins".to_vec(),
        rect: Rect::from_xywh(1, 0, 3, 3),
        channels: (-1..3).map(plane).collect(),
        blocks: vec![TaggedBlock::unicode_name("Margins")],
        ..Default::default()
    }
}

fn open() -> Document {
    let mut f = testgen::small(Version::Psd, Compression::Raw);
    f.layers_mut().push(margins_record());
    import("x.psd", &f.to_bytes().expect("write psd")).expect("import").document
}

fn saved_rect(d: &Document) -> Rect {
    let bytes = export(d, "x.psd", &ExportOptions::default()).expect("export").bytes;
    let f = PsdFile::from_bytes(&bytes).expect("reparse");
    f.layers().iter().find(|r| r.name() == "Margins").expect("record").rect
}

#[test]
fn an_unedited_layer_keeps_its_stored_rect() {
    let d = open();
    assert_eq!(saved_rect(&d), Rect::from_xywh(1, 0, 3, 3));
    // And again after a second round trip.
    let bytes = export(&d, "x.psd", &ExportOptions::default()).expect("export").bytes;
    let d2 = import("x.psd", &bytes).expect("reimport").document;
    assert_eq!(saved_rect(&d2), Rect::from_xywh(1, 0, 3, 3));
}

#[test]
fn pixels_outside_the_stored_rect_write_their_own_bounds() {
    let mut d = open();
    let l = d.layers.iter_mut().find(|l| l.name == "Margins").expect("layer");
    let LayerContent::Raster(s) = &mut l.content else { panic!("not a pixel layer") };
    s.fill_rect(photocraft_geom::Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 1.0]);
    // The content now spans x 0..3, y 0..2: past the stored rect's left edge.
    assert_eq!(saved_rect(&d), Rect::from_xywh(0, 0, 3, 2));
}

#[test]
fn a_huge_stored_rect_is_not_reused() {
    let mut d = open();
    let l = d.layers.iter_mut().find(|l| l.name == "Margins").expect("layer");
    // A record rect import kept although it refused to decode the layer, around the pixels.
    l.psd_rect = Some(photocraft_geom::Rect::new(-1, -1, 300_000, 300_000));
    // The save writes the pixels' own bounds, quickly, not the whole stored area.
    assert_eq!(saved_rect(&d), Rect::from_xywh(2, 1, 1, 1));
}

/// A new layer has no stored PSD margins. Generate the clear white border and ink in memory (#27520).
#[test]
fn clear_colour_does_not_enlarge_the_artwork_or_crop_its_mask() {
    let mut doc = Document::new("Margins", Size::new(400, 300), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Artwork", doc.pixel_format());
    let pixels = layer.surface_mut().unwrap();
    pixels.fill_rect(doc.bounds(), &[1.0, 1.0, 1.0, 0.0]);
    let ink = PixelRect::new(100, 80, 300, 220);
    pixels.fill_rect(ink, &[0.0, 0.0, 0.0, 1.0]);
    let mut mask = LayerMask::reveal_all();
    mask.surface.write_pixel(5, 6, &[0.0]);
    layer.mask = Some(mask);
    doc.layers.push(layer);

    let bytes = export(&doc, "art.psd", &ExportOptions::default()).unwrap().bytes;
    let file = PsdFile::from_bytes(&bytes).unwrap();
    let record = file.layers().iter().find(|layer| layer.name() == "Artwork").unwrap();
    assert_eq!(record.rect, Rect::from_xywh(ink.x0, ink.y0, ink.width(), ink.height()));
    let back = import("art.psd", &bytes).unwrap().document;
    let saved = &back.layers[0];
    let pixels = saved.surface().unwrap();
    assert_eq!(pixels.content_bounds(), ink);
    assert!(pixels.same_pixels(doc.layers[0].surface().unwrap()));
    assert_eq!(saved.mask.as_ref().unwrap().surface.pixel(5, 6), vec![0.0]);
    assert_eq!(saved.mask.as_ref().unwrap().surface.pixel(6, 6), vec![1.0]);

    // Layer effects can extend across the transparent border when transparency does not shape the layer.
    doc.layers[0].advanced.transparency_shapes = false;
    let bytes = export(&doc, "art.psd", &ExportOptions::default()).unwrap().bytes;
    let file = PsdFile::from_bytes(&bytes).unwrap();
    assert_eq!(file.layers()[0].rect, Rect::from_xywh(0, 0, doc.size.width, doc.size.height));
}

#[test]
fn clear_margins_keep_a_linked_pattern_in_place_on_a_layer_or_its_parent_group() {
    use photocraft_color::BlendMode;
    use photocraft_doc::{Effect, FxCommon, Pattern, PixelFormat, Surface};

    // A two-colour tile and a one-pixel margin make a change of origin visible.
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
    tile.write_pixel(1, 0, &[0.0, 0.0, 1.0, 1.0]);
    let pattern = Pattern::new("Stripes", tile, 2, 1);
    for grouped in [false, true] {
        let mut doc = Document::new("Pattern", Size::new(5, 3), ColorMode::Rgb, SampleType::U8);
        let mut layer = Layer::raster("Ink", doc.pixel_format());
        let pixels = layer.surface_mut().unwrap();
        pixels.fill_rect(doc.bounds(), &[1.0, 1.0, 1.0, 0.0]);
        let ink = PixelRect::new(1, 0, 4, 3);
        pixels.fill_rect(ink, &[0.0, 0.0, 0.0, 1.0]);
        let mut sibling = Layer::new("Plain", layer.content.clone());
        sibling.visible = false;
        if grouped {
            layer = Layer::group("Outer", vec![Layer::group("Inner", vec![layer])]);
        }
        layer.effects.items.push(Effect::PatternOverlay {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            name: pattern.name.clone(),
            id: pattern.id.clone(),
            scale: 1.0,
            angle: 0.0,
            link: true,
            phase: (0.0, 0.0),
        });
        doc.patterns.push(pattern.clone());
        doc.layers.push(layer);
        doc.layers.push(sibling);
        let before = photocraft_compose::flatten(&doc);
        assert_ne!(before.get(1, 1), before.get(2, 1), "the stripes must be visible");
        let bytes = export(&doc, "linked.psd", &ExportOptions::default()).unwrap().bytes;
        let back = import("linked.psd", &bytes).unwrap().document;
        assert_eq!(photocraft_compose::flatten(&back).to_rgba8(), before.to_rgba8(), "grouped: {grouped}");
        assert_eq!(back.layers[1].psd_rect, Some(ink), "the next sibling still trims its clear margins");
    }
}
