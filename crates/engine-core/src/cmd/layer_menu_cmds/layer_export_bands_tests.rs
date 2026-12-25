//! Layer › Export As and Quick Export as PNG composite the layer a band at a time: the picture is
//! the one composited whole, and a refused buffer is a message.

use photocraft_doc::Size;

use super::*;

/// The layer composited and stored in one piece, as the bands must come out.
fn in_one_piece(doc: &Document, id: LayerId) -> Document {
    let l = doc.layer(id).unwrap();
    let clip = clipping_stack(doc, id);
    let group = clip.is_none() && l.is_group();
    let mut tmp = doc.clone();
    tmp.layers = clip.unwrap_or_else(|| vec![export_base(l)]).into();
    let area = export_bounds(&tmp.layers[0], doc.bounds()).unwrap_or(doc.bounds()).intersect(&doc.bounds());
    let mut buf = photocraft_compose::render(&tmp, area);
    let mut b = Rect::EMPTY;
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            if buf.get(x, y)[3] > 0.0 {
                b = b.union(&Rect::new(x, y, x + 1, y + 1));
            }
        }
    }
    if group && doc.mode == ColorMode::Rgb && doc.depth == SampleType::U8 {
        never_painted_to_white(&mut buf.px, area, &painted_reach(&tmp.layers[0], area), "a test").unwrap();
    }
    let fmt = doc.pixel_format();
    let px: Vec<f32> =
        (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).flat_map(|(x, y)| photocraft_raster::from_rgba(&fmt, buf.get(x, y))).collect();
    let mut surf = Surface::new(fmt);
    surf.write_region(Rect::from_xywh(0, 0, b.width(), b.height()), &px);
    let mut out = Document::new("whole", Size::new(b.width(), b.height()), doc.mode, doc.depth);
    out.layers.push(Layer::new("whole", LayerContent::Raster(surf)));
    out
}

fn soft(doc: &Document, name: &str, r: Rect) -> Layer {
    let mut l = Layer::raster(name, doc.pixel_format());
    let px: Vec<f32> = (0..r.width() * r.height())
        .flat_map(|i| photocraft_raster::from_rgba(&doc.pixel_format(), [0.8, (i % 7) as f32 / 6.0, 0.2, (i % 5) as f32 / 4.0]))
        .collect();
    l.surface_mut().unwrap().write_region(r, &px);
    l
}

/// A layer off the canvas on two sides, one with a style, a group of two distant parts, and a
/// clipped layer with its base; over several bands of 256 rows.
fn document(mode: ColorMode, depth: SampleType) -> Document {
    let mut doc = Document::new("export", Size::new(90, 900), mode, depth);
    let mut styled = soft(&doc, "styled", Rect::new(20, 240, 60, 530));
    styled.effects.items.push(Effect::default_drop_shadow());
    let group = Layer::group("group", vec![soft(&doc, "a", Rect::new(5, 11, 30, 40)), soft(&doc, "b", Rect::new(50, 700, 81, 820))]);
    let mut clipped = soft(&doc, "clipped", Rect::new(0, 300, 90, 800));
    clipped.clipped = true;
    let layers = vec![soft(&doc, "off canvas", Rect::new(-31, 130, 44, 1_000)), styled, group, soft(&doc, "base", Rect::new(13, 250, 70, 780)), clipped];
    doc.layers = layers.into();
    doc
}

fn pixels(doc: &Document) -> (Size, Vec<u32>) {
    (doc.size, doc.layers[0].surface().unwrap().read_region(doc.bounds()).into_iter().map(f32::to_bits).collect())
}

#[test]
fn a_layer_exported_in_bands_is_the_one_composited_whole() {
    use ColorMode::{Cmyk, Grayscale, Lab, Rgb};
    use SampleType::{F32, U8, U16};
    for (mode, depth) in [(Rgb, U8), (Rgb, U16), (Rgb, F32), (Grayscale, U8), (Grayscale, F32), (Cmyk, U8), (Lab, U16)] {
        let doc = document(mode, depth);
        for l in doc.layers.iter() {
            let whole = pixels(&in_one_piece(&doc, l.id));
            assert!(pixels(&layer_document_in_bands(&doc, l.id, 256).unwrap()) == whole, "{} in {mode:?} {depth:?}", l.name);
            assert!(pixels(&layer_document(&doc, l.id).unwrap()) == whole, "{} in {mode:?} {depth:?}, one band", l.name);
        }
    }
}

#[test]
fn a_refused_buffer_is_a_message_and_keeps_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layer.png");
    std::fs::write(&path, b"the old file").unwrap();
    let mut s = crate::session();
    s.add_document(document(ColorMode::Rgb, SampleType::U8), None);
    // A group: the list of what it painted is a buffer too.
    let id = s.active().unwrap().doc.layers[2].id.0;
    let mut refused = 0;
    loop {
        crate::allocation::fail_after_for_test(refused);
        let result = s.execute("layer.quickExportAsPng", json!({"layer": id, "path": path.to_str().unwrap()}));
        let Err(why) = result else { break };
        assert!(why.to_string().contains("not enough memory"), "{why}");
        assert_eq!(std::fs::read(&path).unwrap(), b"the old file");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "a partial file is left");
        refused += 1;
    }
    crate::allocation::fail_after_for_test(usize::MAX);
    assert!(refused > 0, "no buffer of the export could be refused");
    assert_ne!(std::fs::read(&path).unwrap(), b"the old file");
}
