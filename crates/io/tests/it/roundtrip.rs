//! Document → PSD → Document round trips.

use crate::common;

use common::*;
use craft_psd::PsdFile;
use photocraft_color::{ColorMode, SampleType};
use photocraft_io::*;

fn roundtrip(doc: &photocraft_doc::Document) -> photocraft_doc::Document {
    let r = export(doc, "x.psd", &ExportOptions::default()).expect("export");
    let file = PsdFile::from_bytes(&r.bytes).expect("parse");
    // Written files are byte-stable through the psd crate.
    assert_eq!(file.to_bytes().unwrap(), r.bytes);
    let imp = import("x.psd", &r.bytes).expect("import");
    imp.document
}

macro_rules! rt_case {
    ($name:ident, $mode:expr, $depth:expr, $f:expr) => {
        #[test]
        fn $name() {
            let d = gen_doc($mode, $depth, $f);
            let back = roundtrip(&d);
            assert_docs_eq(&d, &back);
        }
    };
}

rt_case!(rt_rgb8_all, ColorMode::Rgb, SampleType::U8, Features::ALL);
rt_case!(rt_rgb16_all, ColorMode::Rgb, SampleType::U16, Features::ALL);
rt_case!(rt_rgb32_all, ColorMode::Rgb, SampleType::F32, Features::ALL);
rt_case!(rt_gray8_all, ColorMode::Grayscale, SampleType::U8, Features::ALL);
rt_case!(rt_gray16_all, ColorMode::Grayscale, SampleType::U16, Features::ALL);
rt_case!(rt_gray32_all, ColorMode::Grayscale, SampleType::F32, Features::ALL);
rt_case!(rt_cmyk8_all, ColorMode::Cmyk, SampleType::U8, Features::ALL);
rt_case!(rt_cmyk16_all, ColorMode::Cmyk, SampleType::U16, Features::ALL);
rt_case!(rt_lab8_all, ColorMode::Lab, SampleType::U8, Features::ALL);
rt_case!(rt_lab16_all, ColorMode::Lab, SampleType::U16, Features::ALL);
rt_case!(rt_rgb8_pixels, ColorMode::Rgb, SampleType::U8, Features::PIXELS);
rt_case!(rt_gray16_pixels, ColorMode::Grayscale, SampleType::U16, Features::PIXELS);
rt_case!(rt_cmyk8_pixels, ColorMode::Cmyk, SampleType::U8, Features::PIXELS);

#[test]
fn psb_roundtrip() {
    let d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::ALL);
    let r = export(&d, "x.psb", &ExportOptions::default()).unwrap();
    assert_eq!(r.bytes[5], 2);
    let back = import("x.psb", &r.bytes).unwrap().document;
    assert_docs_eq(&d, &back);
}

#[test]
fn force_psb_option() {
    let d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let r = export(&d, "x.psd", &ExportOptions { force_psb: true, ..Default::default() }).unwrap();
    assert_eq!(r.bytes[5], 2);
}

#[test]
fn import_sets_name() {
    let d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let r = export(&d, "psd", &ExportOptions::default()).unwrap();
    assert_eq!(import("hello.psd", &r.bytes).unwrap().document.name, "hello.psd");
}

#[test]
fn empty_document() {
    let d = photocraft_doc::Document::new("e", photocraft_geom::Size::new(4, 3), ColorMode::Rgb, SampleType::U8);
    let back = roundtrip(&d);
    // A flattened, fully transparent file comes back as one background layer.
    assert!(back.layers.len() <= 1);
    assert_eq!(back.size, d.size);
}

/// A header declaring a zero width or height is corrupt (the spec range starts at 1): opening it
/// fails instead of producing an empty document, and a zero-sized document is never written.
#[test]
fn zero_sized_psd_is_rejected() {
    let d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let good = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
    for range in [14..18, 18..22, 14..22] {
        let mut b = good.clone();
        b[range.clone()].fill(0);
        let err = import("z.psd", &b).expect_err("zero-sized header must not open");
        assert!(err.to_string().contains("at least 1x1"), "{range:?}: {err}");
    }
    let empty = photocraft_doc::Document::new("e", photocraft_geom::Size::new(0, 3), ColorMode::Rgb, SampleType::U8);
    assert!(export(&empty, "x.psd", &ExportOptions::default()).is_err());
}

#[test]
fn round_trip_reaches_a_fixed_point() {
    // The first export renders fill layers ourselves; after import they carry
    // those pixels as their fill cache, so from the second generation on the
    // bytes are identical.
    let d = gen_doc(ColorMode::Rgb, SampleType::U16, Features::ALL);
    let a = export(&d, "a.psd", &ExportOptions::default()).unwrap().bytes;
    let b = export(&import("a.psd", &a).unwrap().document, "a.psd", &ExportOptions::default()).unwrap().bytes;
    let c = export(&import("b.psd", &b).unwrap().document, "a.psd", &ExportOptions::default()).unwrap().bytes;
    assert_eq!(b, c, "export(import(x)) == x for x = export(import(export(d)))");
    // Layer records are already stable in the first generation.
    let (fa, fb) = (PsdFile::from_bytes(&a).unwrap(), PsdFile::from_bytes(&b).unwrap());
    assert_eq!(fa.layers(), fb.layers());
}

#[test]
fn text_shape_smart_raw_blocks_survive() {
    use photocraft_doc::*;
    use std::sync::Arc;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let fmt = d.pixel_format();
    let cache = pattern(fmt, photocraft_geom::Rect::new(1, 1, 6, 4), 42, true);
    let placed = Arc::new(vec![1u8, 2, 3, 4]);
    let mut smart = Layer::new(
        "Smart",
        LayerContent::Smart(SmartObject {
            contents_id: SmartContentsId::fresh(),
            vector_preview: None,
            svgz_as_vector: false,
            source: SmartSource::Linked { path: String::new() },
            source_size: None,
            transform: photocraft_geom::Affine::IDENTITY,
            smart_filters: vec![],
            cache: Some(cache.clone()),
            psd_raw: Some(placed.clone()),
            filters_enabled: true,
            filter_mask: None,
            filter_mask_deleted: false,
            warp: None,
            stack_mode: None,
            interpolation: Default::default(),
            drawn_interpolation: None,
            perspective: None,
            tiling: None,
        }),
    );
    smart.psd_blocks = vec![(*b"PlLd", Arc::new(vec![0; 4])), (*b"vmsk", Arc::new(vec![5; 8])), (*b"luni", Arc::new(vec![0; 8]))];
    // The typed vector mask (as import produces it) keeps the raw block while unchanged.
    smart.vector_mask = photocraft_io::vector_map::vector_mask_from_block(&[5; 8], d.size.width, d.size.height);
    d.layers.push(smart);
    let mut shape = Layer::new("Shape", LayerContent::Shape(ShapeLayer { fill: None, cache: Some(cache.clone()), psd_raw: None, ..Default::default() }));
    shape.psd_blocks = vec![(*b"vscg", Arc::new(vec![1, 2, 3, 4])), (*b"vmsk", Arc::new(vec![7; 8]))];
    if let LayerContent::Shape(s) = &mut shape.content {
        s.path = photocraft_io::vector_map::path_from_vmsk(&[7; 8], d.size.width, d.size.height).unwrap().0;
    }
    d.layers.push(shape);
    let back = roundtrip(&d);
    let n = back.layers.len();
    let (bs, bsh) = (&back.layers[n - 2], &back.layers[n - 1]);
    assert!(matches!(bs.content, LayerContent::Smart(_)));
    assert!(matches!(bsh.content, LayerContent::Shape(_)));
    // psd_raw overrides the PlLd entry; the stale luni is regenerated, not kept.
    assert!(bs.psd_blocks.contains(&(*b"PlLd", placed.clone())));
    assert!(bs.psd_blocks.iter().any(|b| &b.0 == b"vmsk"));
    assert!(!bs.psd_blocks.iter().any(|b| &b.0 == b"luni"));
    if let LayerContent::Smart(s) = &bs.content {
        assert_eq!(s.psd_raw.as_deref(), Some(&*placed));
    }
    if let LayerContent::Shape(s) = &bsh.content {
        assert_eq!(s.psd_raw.as_deref(), Some(&vec![7u8; 8]));
    }
    assert_eq!(bsh.psd_blocks, d.layers[n - 1].psd_blocks);
}

/// The private compressed-SVG block: a payload this version does not know is kept on an unchanged Smart Object, and the
/// one it knows is written once, from the typed flag.
#[test]
fn smart_object_svgz_vector_block_keeps_unknown_payloads() {
    use photocraft_doc::*;
    use std::sync::Arc;
    let unknown = vec![0u8, 0, 0, 2];
    let v1 = vec![0u8, 0, 0, 1];
    for (flag, kept, expected) in [(false, unknown.clone(), vec![unknown.clone()]), (true, v1.clone(), vec![v1.clone()])] {
        let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
        let cache = pattern(d.pixel_format(), photocraft_geom::Rect::new(1, 1, 6, 4), 42, true);
        let mut smart = Layer::new(
            "Smart",
            LayerContent::Smart(SmartObject {
                contents_id: SmartContentsId::fresh(),
                vector_preview: None,
                svgz_as_vector: flag,
                source: SmartSource::Linked { path: String::new() },
                transform: photocraft_geom::Affine::IDENTITY,
                smart_filters: vec![],
                cache: Some(cache),
                psd_raw: Some(Arc::new(vec![1u8, 2, 3, 4])),
                filters_enabled: true,
                filter_mask: None,
                filter_mask_deleted: false,
                warp: None,
                stack_mode: None,
                interpolation: None,
                drawn_interpolation: None,
                perspective: None,
                tiling: None,
                source_size: None,
            }),
        );
        smart.psd_blocks = vec![(*b"PlLd", Arc::new(vec![0; 4])), (*b"pcVz", Arc::new(kept))];
        d.layers.push(smart);
        let back = roundtrip(&d);
        let layer = back.layers.last().unwrap();
        let blocks: Vec<Vec<u8>> = layer.psd_blocks.iter().filter(|(k, _)| k == b"pcVz").map(|(_, data)| data.to_vec()).collect();
        assert_eq!(blocks, expected, "pcVz blocks with svgz_as_vector = {flag}");
        let LayerContent::Smart(sm) = &layer.content else { panic!("a smart object") };
        assert_eq!(sm.svgz_as_vector, flag);
    }
}

/// An unknown `pcVz` payload stored ahead of the marker does not hide the marker on reopen.
#[test]
fn smart_object_svgz_marker_is_found_behind_an_unknown_payload() {
    use photocraft_doc::*;
    use std::sync::Arc;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let cache = pattern(d.pixel_format(), photocraft_geom::Rect::new(1, 1, 6, 4), 42, true);
    let mut smart = Layer::new(
        "Smart",
        LayerContent::Smart(SmartObject {
            contents_id: SmartContentsId::fresh(),
            vector_preview: None,
            svgz_as_vector: true,
            source: SmartSource::Linked { path: String::new() },
            transform: photocraft_geom::Affine::IDENTITY,
            smart_filters: vec![],
            cache: Some(cache),
            psd_raw: Some(Arc::new(vec![1u8, 2, 3, 4])),
            filters_enabled: true,
            filter_mask: None,
            filter_mask_deleted: false,
            warp: None,
            stack_mode: None,
            interpolation: None,
            drawn_interpolation: None,
            perspective: None,
            tiling: None,
            source_size: None,
        }),
    );
    smart.psd_blocks = vec![(*b"PlLd", Arc::new(vec![0; 4])), (*b"pcVz", Arc::new(vec![0u8, 0, 0, 2]))];
    d.layers.push(smart);
    let once = roundtrip(&d);
    let LayerContent::Smart(sm) = &once.layers.last().unwrap().content else { panic!("a smart object") };
    assert!(sm.svgz_as_vector, "the marker written after the unknown payload is read back");
    // A second save and reopen keeps it.
    let twice = roundtrip(&once);
    let LayerContent::Smart(sm) = &twice.layers.last().unwrap().content else { panic!("a smart object") };
    assert!(sm.svgz_as_vector);
}

/// Photoshop's placed-layer data has no field for the method a smart object is drawn with, so a private block keeps it.
/// A save writes it from the object, replacing the block the file came with.
#[test]
fn smart_object_drawing_method_survives_psd() {
    use photocraft_doc::*;
    use photocraft_geom::Interpolation;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let cache = pattern(d.pixel_format(), photocraft_geom::Rect::new(1, 1, 6, 4), 42, true);
    let mut sm = SmartObject::new(SmartSource::Linked { path: String::new() }, photocraft_geom::Affine::IDENTITY, Some(cache));
    sm.psd_raw = Some(std::sync::Arc::new(vec![1u8, 2, 3, 4]));
    let mut layer = Layer::new("Smart", LayerContent::Smart(sm));
    layer.psd_blocks = vec![(*b"PlLd", std::sync::Arc::new(vec![0; 4]))];
    d.layers.push(layer);
    for (explicit, drawn) in [
        (None, Some(Interpolation::BicubicSharper)),
        // An explicit pick wins over what the preference drew.
        (Some(Interpolation::Bicubic), Some(Interpolation::BicubicAutomatic)),
        (Some(Interpolation::Nearest), None),
        (None, None),
    ] {
        let Some(LayerContent::Smart(sm)) = d.layers.last_mut().map(|l| &mut l.content) else { panic!("a smart object") };
        (sm.interpolation, sm.drawn_interpolation) = (explicit, drawn);
        d = roundtrip(&d);
        let Some(LayerContent::Smart(sm)) = d.layers.last().map(|l| &l.content) else { panic!("a smart object") };
        assert_eq!((sm.interpolation, sm.drawn_interpolation), (None, explicit.or(drawn)));
    }
}

/// PSD has no field for a smart object's tiling either: a private block keeps it, and goes when the tiling does.
#[test]
fn smart_object_tiling_survives_psd() {
    use photocraft_doc::*;
    use photocraft_geom::TileRepeat;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let cache = pattern(d.pixel_format(), photocraft_geom::Rect::new(1, 1, 6, 4), 42, true);
    let mut sm = SmartObject::new(SmartSource::Linked { path: String::new() }, photocraft_geom::Affine::IDENTITY, Some(cache));
    sm.psd_raw = Some(std::sync::Arc::new(vec![1u8, 2, 3, 4]));
    let mut layer = Layer::new("Smart", LayerContent::Smart(sm));
    layer.psd_blocks = vec![(*b"PlLd", std::sync::Arc::new(vec![0; 4]))];
    d.layers.push(layer);
    let mirrored = SmartTiling { across: TileRepeat::Mirror, down: TileRepeat::Off, contents: Some([5.0, 3.0]), ..Default::default() };
    for tiling in [Some(mirrored), Some(SmartTiling { contents: mirrored.contents, ..Default::default() }), None] {
        let Some(LayerContent::Smart(sm)) = d.layers.last_mut().map(|l| &mut l.content) else { panic!("a smart object") };
        sm.tiling = tiling;
        d = roundtrip(&d);
        let Some(LayerContent::Smart(sm)) = d.layers.last().map(|l| &l.content) else { panic!("a smart object") };
        assert_eq!(sm.tiling, tiling);
    }
}

/// A program that keeps blocks it doesn't know but moves the layer leaves its own pixels, not copies for the new place.
#[test]
fn a_tiled_object_moved_by_another_program_opens_untiled() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let cache = pattern(d.pixel_format(), photocraft_geom::Rect::new(1, 1, 6, 4), 42, true);
    let mut sm = SmartObject::new(SmartSource::Linked { path: String::new() }, photocraft_geom::Affine::IDENTITY, Some(cache));
    sm.psd_raw = Some(std::sync::Arc::new(vec![1u8, 2, 3, 4]));
    sm.tiling = Some(SmartTiling { contents: Some([5.0, 3.0]), ..Default::default() });
    let mut layer = Layer::new("Smart", LayerContent::Smart(sm));
    layer.psd_blocks = vec![(*b"PlLd", std::sync::Arc::new(vec![0; 4]))];
    d.layers.push(layer);
    let mut file = export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let at = file.windows(8).position(|w| w == b"8BIMpcTl").expect("the block") + 12;
    // Bounds of its pixels no picture has, the last four numbers of the block, are neither a panic nor a match.
    let bounds = at + 4 + 80 + 8;
    let mut hostile = file.clone();
    for (i, v) in [i32::MIN, i32::MIN, i32::MAX, i32::MAX].into_iter().enumerate() {
        hostile[bounds + 4 * i..bounds + 4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    let opened = import("x.psd", &hostile).unwrap().document;
    assert!(matches!(opened.layers.last().map(|l| &l.content), Some(LayerContent::Smart(sm)) if sm.tiling.is_none()));
    // Where the first corner was, after the four bytes of the setting and the size of the contents.
    file[at + 20..at + 28].copy_from_slice(&25.0f64.to_be_bytes());
    let opened = import("x.psd", &file).unwrap().document;
    let Some(LayerContent::Smart(sm)) = opened.layers.last().map(|l| &l.content) else { panic!("a smart object") };
    assert_eq!(sm.tiling, None);
}

/// Nor does one it drew once where it was, however much of the canvas that covers.
#[test]
fn a_tiled_object_drawn_once_by_another_program_opens_untiled() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let (w, h) = (d.size.width as i32, d.size.height as i32);
    let cache = |d: &Document, w: i32| Some(pattern(d.pixel_format(), photocraft_geom::Rect::new(0, 0, w, h), 42, true));
    let mut sm = SmartObject::new(SmartSource::Linked { path: String::new() }, photocraft_geom::Affine::IDENTITY, cache(&d, w));
    sm.psd_raw = Some(std::sync::Arc::new(vec![1u8, 2, 3, 4]));
    sm.tiling = Some(SmartTiling { contents: Some([w as f32 * 0.6, h as f32]), ..Default::default() });
    let mut layer = Layer::new("Smart", LayerContent::Smart(sm));
    layer.psd_blocks = vec![(*b"PlLd", std::sync::Arc::new(vec![0; 4]))];
    d.layers.push(layer);
    let opened = roundtrip(&d);
    let tiling = |d: &Document| match d.layers.last().map(|l| &l.content) {
        Some(LayerContent::Smart(sm)) => sm.tiling,
        _ => panic!("a smart object"),
    };
    assert!(tiling(&opened).is_some());
    // The other program's pixels under the block this one wrote.
    let block = opened.layers.last().unwrap().psd_blocks.iter().find(|(k, _)| k == b"pcTl").cloned().unwrap();
    let mut other = opened.clone();
    let l = other.layers.last_mut().unwrap();
    if let LayerContent::Smart(sm) = &mut l.content {
        (sm.tiling, sm.cache) = (None, cache(&d, (f64::from(w) * 0.6).round() as i32));
    }
    let mut file = export(&other, "x.psd", &ExportOptions::default()).unwrap().bytes;
    assert!(!file.windows(4).any(|w| w == b"pcTl"));
    // In place of a block of the same length the exporter keeps as it is.
    l_block(&mut other, b"zzTl", &block.1);
    file = export(&other, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let at = file.windows(8).position(|w| w == b"8BIMzzTl").expect("the stand-in") + 4;
    file[at..at + 4].copy_from_slice(b"pcTl");
    assert_eq!(tiling(&import("x.psd", &file).unwrap().document), None);
}

fn l_block(d: &mut photocraft_doc::Document, key: &[u8; 4], data: &std::sync::Arc<Vec<u8>>) {
    if let Some(l) = d.layers.last_mut() {
        l.psd_blocks.push((*key, data.clone()));
    }
}

#[test]
fn raster_layer_blocks_preserved() {
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let blocks =
        vec![(*b"vmsk", std::sync::Arc::new(vec![0u8; 12])), (*b"clbl", std::sync::Arc::new(vec![0u8, 0, 0, 0])), (*b"Zzzz", std::sync::Arc::new(vec![1u8]))];
    d.layers[1].psd_blocks = blocks.clone();
    // `clbl` is written from the field (in place), so the field agrees with the preserved block.
    d.layers[1].advanced = photocraft_doc::AdvancedBlending { blend_clipped: false, ..Default::default() };
    d.layers[1].vector_mask = photocraft_io::vector_map::vector_mask_from_block(&[0; 12], d.size.width, d.size.height);
    let back = roundtrip(&d);
    // An unaligned layer block comes back with zero padding inside the length.
    let mut expected = blocks.clone();
    expected[2].1 = std::sync::Arc::new(vec![1u8, 0, 0, 0]);
    assert_eq!(back.layers[1].psd_blocks, expected);
    assert_eq!(roundtrip(&back).layers[1].psd_blocks, expected, "stable after the first save");
    assert_eq!(back.layers[1].vector_mask, d.layers[1].vector_mask);
}

#[test]
fn psd_ids_are_kept_and_deduplicated() {
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    d.layers[0].psd_id = Some(500);
    d.layers[1].psd_id = Some(500); // duplicate: second gets a fresh id
    d.layers[2].psd_id = Some(3);
    let back = roundtrip(&d);
    assert_eq!(back.layers[0].psd_id, Some(500));
    assert_ne!(back.layers[1].psd_id, Some(500));
    assert_eq!(back.layers[2].psd_id, Some(3));
    let ids: Vec<u32> = back.walk().iter().filter_map(|(_, _, l)| l.psd_id).collect();
    let set: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(set.len(), ids.len(), "ids unique");
}

#[test]
fn edited_adjustment_regenerates_block_unedited_keeps_raw() {
    use photocraft_doc::*;
    use std::sync::Arc;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    // Levels block with non-default extra records (record 5 changed).
    let base =
        Adjustment::Levels { master: adjust::LevelsChannel::default(), per_channel: Default::default(), space: Default::default(), black: Default::default() };
    let mut l = Layer::new("lv", LayerContent::Adjustment(base.clone()));
    let psd = document_to_psd(&{
        let mut t = d.clone();
        t.layers.push(l.clone());
        t
    })
    .unwrap();
    let rec = psd.layers().iter().find(|r| r.name() == "lv").unwrap();
    let mut raw = rec.block(b"levl").unwrap().data.clone();
    raw[2 + 5 * 10 + 1] = 7; // record 5 in_black = 7 (not modelled)
    l.psd_blocks = vec![(*b"levl", Arc::new(raw.clone()))];
    d.layers.push(l);
    let f = document_to_psd(&d).unwrap();
    assert_eq!(f.layers().iter().find(|r| r.name() == "lv").unwrap().block(b"levl").unwrap().data, raw, "unchanged: raw kept");
    if let LayerContent::Adjustment(Adjustment::Levels { master, .. }) = &mut d.layers.last_mut().unwrap().content {
        master.in_black = 10.0 / 255.0;
    }
    let f = document_to_psd(&d).unwrap();
    let data = &f.layers().iter().find(|r| r.name() == "lv").unwrap().block(b"levl").unwrap().data;
    assert_ne!(data, &raw, "edited: regenerated");
    assert_eq!(data[3], 10);
}

/// #21294: Photoshop writes Grayscale Levels settings in record 1 with a neutral record 0.
/// Importing must place them in `master` (with neutral `per_channel`) so the Properties panel
/// shows the file's black/white/gamma values instead of 0 and 255, while rendering stays identical
/// and an unedited save preserves the original `levl` block verbatim.
#[test]
fn grayscale_psd_levels_in_record_one_imports_into_master() {
    use photocraft_doc::*;
    let expected = adjust::LevelsChannel { in_black: 15.0 / 255.0, in_white: 230.0 / 255.0, gamma: 1.3, out_black: 10.0 / 255.0, out_white: 245.0 / 255.0 };
    for depth in [SampleType::U8, SampleType::U16] {
        let mut d = gen_doc(ColorMode::Grayscale, depth, Features::PIXELS);
        let neutral = Adjustment::Levels {
            master: adjust::LevelsChannel::default(),
            per_channel: Default::default(),
            space: adjust::ToneSpace::Rgb,
            black: Default::default(),
        };
        d.layers.push(Layer::new("Levels 1", LayerContent::Adjustment(neutral)));
        let mut psd = document_to_psd(&d).unwrap();
        // Rewrite the `levl` block in Photoshop's Grayscale layout: neutral record 0, settings in record 1.
        let rec = psd.layers_mut().iter_mut().find(|r| r.name() == "Levels 1").unwrap();
        let levl = rec.blocks.iter_mut().find(|b| &b.key == b"levl").unwrap();
        let mut data = levl.data.clone();
        let write_rec = |buf: &mut [u8], idx: usize, vals: [u16; 5]| {
            let off = 2 + idx * 10;
            for (k, v) in vals.into_iter().enumerate() {
                buf[off + k * 2..off + k * 2 + 2].copy_from_slice(&v.to_be_bytes());
            }
        };
        write_rec(&mut data, 0, [0, 255, 0, 255, 100]);
        write_rec(&mut data, 1, [15, 230, 10, 245, 130]);
        levl.data = data.clone();
        let bytes = psd.to_bytes().unwrap();

        let imported = import("gray.psd", &bytes).unwrap().document;
        let layer = imported.layers.iter().find(|l| l.name == "Levels 1").unwrap();
        match &layer.content {
            LayerContent::Adjustment(Adjustment::Levels { master, per_channel, .. }) => {
                assert_eq!(master, &expected, "{depth:?}: Properties reads `master`");
                assert_eq!(per_channel, &<[adjust::LevelsChannel; 3]>::default(), "{depth:?}: per_channel stays neutral");
            }
            other => panic!("{depth:?}: unexpected content {other:?}"),
        }

        // Composite matches a document whose `master` carries those settings directly.
        let mut ref_doc = d.clone();
        if let LayerContent::Adjustment(Adjustment::Levels { master, .. }) = &mut ref_doc.layers.last_mut().unwrap().content {
            *master = expected.clone();
        }
        let got_flat = photocraft_compose::flatten(&imported);
        let ref_flat = photocraft_compose::flatten(&ref_doc);
        assert!(max_diff(&got_flat.px, &ref_flat.px) < 1e-5, "{depth:?}: composite matches");

        // Re-exporting without edits keeps Photoshop's original `levl` block verbatim.
        let reexported = document_to_psd(&imported).unwrap();
        let kept = reexported.layers().iter().find(|r| r.name() == "Levels 1").unwrap().block(b"levl").unwrap();
        assert_eq!(kept.data, data, "{depth:?}: unedited re-export preserves original levl block");
    }
}

#[test]
fn text_layer_roundtrip_with_tysh() {
    use craft_psd::descriptor::{Descriptor, UnicodeString, Value, VersionedDescriptor};
    use photocraft_doc::*;
    // Minimal TySh: version, transform, text version, text descriptor, warp.
    let mut tysh = 1u16.to_be_bytes().to_vec();
    for v in [1.0f64, 0.0, 0.0, 1.0, 3.0, 4.0] {
        tysh.extend_from_slice(&v.to_be_bytes());
    }
    tysh.extend_from_slice(&50u16.to_be_bytes());
    let text = Descriptor::new("TxLr").with("Txt ", Value::Text(UnicodeString::new_nul("Hello")));
    tysh.extend(VersionedDescriptor::new(text).to_bytes());
    tysh.extend_from_slice(&1u16.to_be_bytes());
    tysh.extend(VersionedDescriptor::new(Descriptor::new("warp")).to_bytes());
    tysh.extend_from_slice(&[0; 16]);
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let fmt = d.pixel_format();
    d.layers.push(Layer::new(
        "Hello",
        LayerContent::Text(TextLayer {
            text: "Hello".into(),
            font_family: String::new(),
            size_pt: 0.0,
            color: photocraft_color::Color::BLACK,
            transform: photocraft_geom::Affine { m: [1.0, 0.0, 0.0, 1.0, 3.0, 4.0] },
            cache: Some(pattern(fmt, photocraft_geom::Rect::new(3, 4, 9, 8), 5, true)),
            psd_raw: Some(std::sync::Arc::new(tysh)),
            ..Default::default()
        }),
    ));
    let back = roundtrip(&d);
    let t = back.layers.last().unwrap();
    match &t.content {
        LayerContent::Text(tl) => {
            assert_eq!(tl.text, "Hello");
            assert_eq!(tl.transform.m, [1.0, 0.0, 0.0, 1.0, 3.0, 4.0]);
        }
        other => panic!("{}", other.kind_name()),
    }
    assert_layers_eq(d.layers.last().unwrap(), t, "");
}

#[test]
fn effects_raw_roundtrip() {
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let mut lfx = vec![0, 0, 0, 0];
    lfx.extend(craft_psd::testgen::sample_descriptor().to_bytes());
    // Typed items and the raw block must agree; the raw bytes are then kept.
    let (master, items) = photocraft_io::effects_map::parse_lfx2(&lfx).unwrap();
    d.layers[1].effects.enabled = master;
    d.layers[1].effects.items = items;
    d.layers[1].effects.psd_raw = Some(std::sync::Arc::new(lfx.clone()));
    let back = roundtrip(&d);
    lfx.resize(lfx.len().next_multiple_of(4), 0);
    d.layers[1].effects.psd_raw = Some(std::sync::Arc::new(lfx));
    assert_docs_eq(&d, &back);
}

#[test]
fn gradient_and_pattern_fills_roundtrip() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    d.layers.push(Layer::new(
        "grad",
        LayerContent::Fill(Fill::gradient(
            vec![(0.0, photocraft_color::Color::rgb(1.0, 0.0, 0.0)), (1.0, photocraft_color::Color::rgb(0.0, 0.0, 1.0))],
            30.0,
            1.0,
            GradientStyle::Diamond,
            true,
        )),
    ));
    d.layers.push(Layer::new(
        "pat",
        LayerContent::Fill(Fill::Pattern { name: "Dots".into(), scale: 0.5, id: String::new(), angle: 0.0, link: true, phase: (0.0, 0.0) }),
    ));
    let back = roundtrip(&d);
    assert_docs_eq(&d, &back);
}

#[test]
fn psd_raw_resources_and_global_blocks_preserved() {
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    d.metadata.psd_resources.push((4001, "named".into(), std::sync::Arc::new(vec![1])));
    d.metadata.psd_global_blocks.push((*b"8BIM", *b"Patt", std::sync::Arc::new(vec![7; 6])));
    d.metadata.psd_global_blocks.push((*b"8B64", *b"lnk2", std::sync::Arc::new(vec![1, 2])));
    let back = roundtrip(&d);
    // A PSD holds no `8B64` blocks (Photoshop refuses the file): a kept PSB block is written as `8BIM`.
    let mut expected = d.metadata.clone();
    expected.psd_global_blocks[1].0 = *b"8BIM";
    // The reopened document also holds the file's merged image for its next save (#4089).
    assert!(back.metadata.psd_merged.is_some());
    assert_eq!(photocraft_doc::Metadata { psd_merged: None, ..back.metadata }, expected);
}

#[test]
fn document_to_psd_direct_api() {
    let d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::ALL);
    let f = document_to_psd(&d).unwrap();
    assert_eq!(f.header.width, 24);
    let (d2, _warnings) = psd_to_document(&f);
    assert_docs_eq(&d, &d2);
}

#[test]
fn big_document_goes_psb_with_warning() {
    let d = photocraft_doc::Document::new("big", photocraft_geom::Size::new(30_001, 1), ColorMode::Grayscale, SampleType::U8);
    let (f, w) = document_to_psd_with(&d, &PsdExportOptions::default()).unwrap();
    assert_eq!(f.header.version, craft_psd::Version::Psb);
    assert!(w.iter().any(|w| w.contains("PSB")));
}

#[test]
fn effects_roundtrip_typed_and_raw() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    d.global_light = GlobalLight { angle: 45.0, altitude: 25.0 };
    d.layers[1].effects.items = vec![
        Effect::default_drop_shadow(),
        Effect::Stroke(StrokeFx {
            common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
            size: 3.0,
            position: StrokePosition::Center,
            paint: FxPaint::Color(photocraft_color::Color::rgb(0.0, 1.0, 0.0)),
            overprint: false,
            fill: Default::default(),
        }),
        Effect::Stroke(StrokeFx {
            common: FxCommon::new(photocraft_color::BlendMode::Normal, 0.5),
            size: 6.0,
            position: StrokePosition::Outside,
            paint: FxPaint::Color(photocraft_color::Color::rgb(0.0, 0.0, 1.0)),
            overprint: false,
            fill: Default::default(),
        }),
    ];
    let back = roundtrip(&d);
    assert_eq!(back.global_light, d.global_light);
    let fx = &back.layers[1].effects;
    assert_eq!(fx.items.len(), 3);
    // Imported in Photoshop's canonical list order — the strokes above the drop shadow whatever
    // order the in-memory document held them in.
    assert!(
        matches!(fx.items[0], Effect::Stroke(_)) && matches!(fx.items[1], Effect::Stroke(_)) && matches!(fx.items[2], Effect::DropShadow(_)),
        "{:?}",
        fx.items
    );
    let raw = fx.psd_raw.clone().expect("lfx2 kept");
    // Unchanged → the same lfx2 bytes are written again.
    let f = document_to_psd(&back).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == back.layers[1].name).unwrap();
    assert_eq!(rec.block(b"lfx2").unwrap().data, *raw);
    // Edited → regenerated.
    let mut edited = back.clone();
    if let Some(Effect::DropShadow(s)) = edited.layers[1].effects.items.last_mut() {
        s.distance = 20.0;
    }
    let f = document_to_psd(&edited).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == back.layers[1].name).unwrap();
    let data = &rec.block(b"lfx2").unwrap().data;
    assert_ne!(data, &*raw);
    let (_, items) = photocraft_io::effects_map::parse_lfx2(data).unwrap();
    assert!(matches!(items.last(), Some(Effect::DropShadow(s)) if s.distance == 20.0), "{items:?}");
}

#[test]
fn group_effects_use_lfxs() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let n = d.layers.iter().position(|l| l.is_group()).unwrap();
    d.layers[n]
        .effects
        .items
        .push(Effect::ColorOverlay { common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0), color: photocraft_color::Color::rgb(1.0, 0.0, 0.0) });
    let f = document_to_psd(&d).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == d.layers[n].name && r.section_type().is_folder()).unwrap();
    assert!(rec.block(b"lfxs").is_some() && rec.block(b"lfx2").is_none());
    let (back, _) = psd_to_document(&f);
    assert_eq!(back.layers[n].effects.items.len(), 1);
}

#[test]
fn clearing_effects_drops_stale_blocks() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    d.layers[1].effects.items.push(Effect::default_drop_shadow());
    let back = roundtrip(&d);
    let mut cleared = back.clone();
    cleared.layers[1].effects = Effects { enabled: true, ..Default::default() };
    let f = document_to_psd(&cleared).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == back.layers[1].name).unwrap();
    assert!(rec.block(b"lfx2").is_none());
}

#[test]
fn link_groups_and_effects_reference_round_trip() {
    use photocraft_doc::{Document, Layer, LayerContent, Size};
    let mut d = Document::new("l", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let fmt = d.pixel_format();
    let mut a = Layer::raster("a", fmt);
    a.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
    a.link_group = Some(7);
    a.effects.reference = Some((-201.0, 47.5));
    let mut b = Layer::raster("b", fmt);
    b.link_group = Some(7);
    let mut inner = Layer::raster("inner", fmt);
    inner.link_group = Some(3);
    let g = Layer::group("g", vec![inner]);
    d.layers = vec![a, b, g].into();
    let back = roundtrip(&d);
    assert_eq!(back.layers[0].link_group, Some(7));
    assert_eq!(back.layers[1].link_group, Some(7));
    assert_eq!(back.layers[2].link_group, None);
    let LayerContent::Group(gb) = &back.layers[2].content else { panic!() };
    assert_eq!(gb.children[0].link_group, Some(3));
    assert_eq!(back.layers[0].effects.reference, Some((-201.0, 47.5)));
    assert_eq!(back.layers[1].effects.reference, None);
    // Unchanged documents write the same resource bytes again.
    let r1 = export(&back, "x.psd", &ExportOptions::default()).unwrap().bytes;
    let f1 = PsdFile::from_bytes(&r1).unwrap();
    let res = |f: &PsdFile| f.resources.iter().find(|r| r.id == 1026).map(|r| r.data.clone());
    let f0 = PsdFile::from_bytes(&export(&d, "x.psd", &ExportOptions::default()).unwrap().bytes).unwrap();
    assert_eq!(res(&f1), res(&f0));
    // One u16 per record: a, b, divider, inner, group (bottom first).
    assert_eq!(res(&f0).unwrap(), vec![0, 7, 0, 7, 0, 0, 0, 3, 0, 0]);
    // Large engine ids are renumbered by first appearance.
    let mut big = d.clone();
    big.layers[0].link_group = Some(1 << 40);
    big.layers[1].link_group = Some(1 << 40);
    let fb = PsdFile::from_bytes(&export(&big, "x.psd", &ExportOptions::default()).unwrap().bytes).unwrap();
    assert_eq!(res(&fb).unwrap(), vec![0, 1, 0, 1, 0, 0, 0, 2, 0, 0]);
    // Unlinked documents write no 1026.
    let mut none = d.clone();
    none.layers[0].link_group = None;
    none.layers[1].link_group = None;
    if let LayerContent::Group(g) = &mut none.layers[2].content {
        g.children[0].link_group = None;
    }
    let fnone = PsdFile::from_bytes(&export(&none, "x.psd", &ExportOptions::default()).unwrap().bytes).unwrap();
    assert!(res(&fnone).is_none());
}

#[test]
fn channel_restrictions_round_trip_as_brst() {
    use photocraft_doc::{Document, Layer, Size};
    let mut d = Document::new("c", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut a = Layer::raster("a", d.pixel_format());
    a.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
    a.excluded_channels = 0b110;
    let b = Layer::raster("b", d.pixel_format());
    d.layers = vec![a, b].into();
    let f = document_to_psd(&d).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == "a").unwrap();
    assert_eq!(rec.block(b"brst").unwrap().data, vec![0, 0, 0, 1, 0, 0, 0, 2]);
    assert!(f.layers().iter().find(|r| r.name() == "b").unwrap().block(b"brst").is_none());
    let back = roundtrip(&d);
    assert_eq!(back.layers[0].excluded_channels, 0b110);
    assert_eq!(back.layers[1].excluded_channels, 0);
    // Cleared restrictions drop the preserved block.
    let mut cleared = back.clone();
    cleared.layers[0].excluded_channels = 0;
    let f = document_to_psd(&cleared).unwrap();
    assert!(f.layers().iter().find(|r| r.name() == "a").unwrap().block(b"brst").is_none());
}

fn channel_restrictions_psd(payload: Vec<u8>) -> Vec<u8> {
    use craft_psd::{LayerSpec, PixelData, PsdBuilder, TaggedBlock};
    let mut layer = LayerSpec::new("restricted", 0, 0, 1, 1, PixelData::Rgba8(vec![80, 120, 160, 255]));
    layer.extra_blocks = vec![TaggedBlock::new(*b"zBef", vec![1, 2, 3, 4]), TaggedBlock::new(*b"brst", payload), TaggedBlock::new(*b"zAft", vec![5, 6, 7, 8])];
    let mut builder = PsdBuilder::new(1, 1);
    builder.push_layer(layer);
    builder.composite(PixelData::Rgba8(vec![80, 120, 160, 255]));
    builder.to_bytes().unwrap()
}

#[test]
fn channel_restrictions_partial_records_preserve_valid_indices_and_neighboring_blocks() {
    for trailing in [vec![0xaa], vec![0xaa, 0xbb], vec![0xaa, 0xbb, 0xcc]] {
        // The complete indices are 31, 32, 0, 31: 32 is ignored and 31 is a duplicate.
        let mut payload = vec![0, 0, 0, 31, 0, 0, 0, 32, 0, 0, 0, 0, 0, 0, 0, 31];
        payload.extend(trailing);
        let bytes = channel_restrictions_psd(payload.clone());
        let document = import("restrictions.psd", &bytes).unwrap().document;
        let layer = document.layers.iter().find(|layer| layer.name == "restricted").unwrap();
        assert_eq!(layer.excluded_channels, 0x8000_0001);
        assert!(layer.psd_blocks.iter().any(|(key, data)| key == b"brst" && data.as_slice() == payload));

        let saved = export(&document, "restrictions.psd", &ExportOptions::default()).unwrap().bytes;
        let file = PsdFile::from_bytes(&saved).unwrap();
        let record = file.layers().iter().find(|record| record.name() == "restricted").unwrap();
        let preserved: Vec<_> = record.blocks.iter().filter(|block| [*b"zBef", *b"brst", *b"zAft"].contains(&block.key)).collect();
        assert_eq!(preserved.iter().map(|block| block.key).collect::<Vec<_>>(), vec![*b"zBef", *b"brst", *b"zAft"]);
        assert_eq!(preserved[0].data, vec![1, 2, 3, 4]);
        assert_eq!(preserved[1].data, vec![0, 0, 0, 0, 0, 0, 0, 31]);
        assert_eq!(preserved[2].data, vec![5, 6, 7, 8]);
        let reopened = import("restrictions.psd", &saved).unwrap().document;
        assert_eq!(reopened.layers.iter().find(|layer| layer.name == "restricted").unwrap().excluded_channels, 0x8000_0001);
    }
}

#[test]
fn channel_restrictions_without_valid_records_are_omitted() {
    for payload in [vec![], vec![0xaa], vec![0xaa, 0xbb], vec![0xaa, 0xbb, 0xcc], vec![0, 0, 0, 32, 255, 255, 255, 255]] {
        let bytes = channel_restrictions_psd(payload);
        let document = import("restrictions.psd", &bytes).unwrap().document;
        assert_eq!(document.layers.iter().find(|layer| layer.name == "restricted").unwrap().excluded_channels, 0);
        let saved = export(&document, "restrictions.psd", &ExportOptions::default()).unwrap().bytes;
        let file = PsdFile::from_bytes(&saved).unwrap();
        let record = file.layers().iter().find(|record| record.name() == "restricted").unwrap();
        assert!(record.block(b"brst").is_none());
        assert_eq!(record.block(b"zBef").unwrap().data, vec![1, 2, 3, 4]);
        assert_eq!(record.block(b"zAft").unwrap().data, vec![5, 6, 7, 8]);
        let reopened = import("restrictions.psd", &saved).unwrap().document;
        assert_eq!(reopened.layers.iter().find(|layer| layer.name == "restricted").unwrap().excluded_channels, 0);
    }
}

/// Advanced Blending maps to `knko` / `infx` / `clbl` / `tsly` / `lmgm` / `vmgm` (one byte +
/// three of padding), at every depth: non-default values are written, default layers gain no
/// blocks, and imported blocks are rewritten in place.
#[test]
fn advanced_blending_round_trips_as_tagged_blocks() {
    use photocraft_doc::{AdvancedBlending, Document, Knockout, Layer, Size};
    for depth in SampleType::ALL {
        let mut d = Document::new("a", Size::new(8, 8), ColorMode::Rgb, depth);
        let mut a = Layer::raster("a", d.pixel_format());
        a.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
        let adv = AdvancedBlending {
            knockout: Knockout::Deep,
            blend_interior: true,
            blend_clipped: false,
            transparency_shapes: false,
            layer_mask_hides_effects: true,
            vector_mask_hides_effects: true,
        };
        a.advanced = adv;
        let mut g = Layer::group("g", vec![Layer::raster("c", d.pixel_format())]);
        g.advanced.knockout = Knockout::Shallow;
        g.fill_opacity = 128.0 / 255.0;
        let b = Layer::raster("b", d.pixel_format());
        d.layers = vec![a, b, g].into();
        let f = document_to_psd(&d).unwrap();
        let rec = |name: &str| f.layers().iter().find(|r| r.name() == name).unwrap().clone();
        let ra = rec("a");
        for (k, v) in [(b"knko", 2u8), (b"infx", 1), (b"clbl", 0), (b"tsly", 0), (b"lmgm", 1), (b"vmgm", 1)] {
            assert_eq!(ra.block(k).unwrap().data, vec![v, 0, 0, 0], "{depth:?} {}", String::from_utf8_lossy(k));
        }
        for k in [b"knko", b"infx", b"clbl", b"tsly", b"lmgm", b"vmgm"] {
            assert!(rec("b").block(k).is_none(), "default layer gained {}", String::from_utf8_lossy(k));
        }
        assert_eq!(rec("g").block(b"knko").unwrap().data, vec![1, 0, 0, 0]);
        let back = roundtrip(&d);
        assert_eq!(back.layers[0].advanced, adv, "{depth:?}");
        assert!(back.layers[1].advanced.is_default());
        assert_eq!(back.layers[2].advanced.knockout, Knockout::Shallow);
        assert_eq!(back.layers[2].fill_opacity, 128.0 / 255.0);
        // Reset to the defaults: the imported blocks stay (in place) with default values.
        let mut reset = back.clone();
        reset.layers[0].advanced = AdvancedBlending::default();
        let f = document_to_psd(&reset).unwrap();
        let ra = f.layers().iter().find(|r| r.name() == "a").unwrap();
        assert_eq!(ra.block(b"knko").unwrap().data, vec![0, 0, 0, 0]);
        assert_eq!(ra.block(b"clbl").unwrap().data, vec![1, 0, 0, 0]);
        assert!(roundtrip(&reset).layers[0].advanced.is_default());
    }
}

#[test]
fn blend_if_round_trips_as_blending_ranges() {
    use photocraft_doc::{BlendIf, BlendRange, Document, Layer, Size};
    let mut d = Document::new("b", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut a = Layer::raster("a", d.pixel_format());
    a.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0, 1.0, 1.0, 1.0]);
    let mut bi = BlendIf::default();
    // Gray › This Layer: hide the whites, fading from 200 to 230.
    bi.set(0, [BlendRange { black: [0, 0], white: [200, 230] }, BlendRange::FULL]);
    // Green › Underlying Layer: show only over values from 64 up.
    bi.set(2, [BlendRange::FULL, BlendRange { black: [64, 64], white: [255, 255] }]);
    a.blend_if = bi.clone();
    let mut g = Layer::group("g", vec![Layer::raster("c", d.pixel_format())]);
    g.blend_if.set(1, [BlendRange { black: [1, 2], white: [3, 4] }, BlendRange::FULL]);
    let b = Layer::raster("b", d.pixel_format());
    d.layers = vec![a, b, g].into();
    let f = document_to_psd(&d).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == "a").unwrap();
    let full = [0u8, 0, 255, 255, 0, 0, 255, 255];
    let mut want = Vec::new();
    want.extend_from_slice(&[0, 0, 200, 230, 0, 0, 255, 255]);
    want.extend_from_slice(&full);
    want.extend_from_slice(&[0, 0, 255, 255, 64, 64, 255, 255]);
    want.extend_from_slice(&full);
    assert_eq!(rec.blending_ranges.data, want);
    // Layers without Blend If keep full ranges for gray + R, G, B.
    let rb = f.layers().iter().find(|r| r.name() == "b").unwrap();
    assert_eq!(rb.blending_ranges, craft_psd::BlendingRanges::full(3));
    let back = roundtrip(&d);
    assert_eq!(back.layers[0].blend_if, bi);
    assert!(back.layers[1].blend_if.is_default());
    assert_eq!(back.layers[2].blend_if.get(1)[0], BlendRange { black: [1, 2], white: [3, 4] });
}

#[test]
fn psd_16bit_layers_with_compatibility_section_open_visible() {
    use photocraft_doc::{Document, Layer, LayerContent, Size};
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    // A 16-bit document with multiple distinct user layers.
    let mut doc = Document::new("Test16", Size::new(50, 50), ColorMode::Rgb, SampleType::U16);
    let fmt = doc.pixel_format();

    let bg_data = vec![255u8; 50 * 50 * 8];
    let bg_surf = Surface::from_interleaved(fmt, Rect::new(0, 0, 50, 50), &bg_data);
    let mut bg = Layer::new("Background", LayerContent::Raster(bg_surf));
    bg.visible = true;
    doc.layers.push(bg);

    let fg_data = vec![128u8; 20 * 20 * 8];
    let fg_surf = Surface::from_interleaved(fmt, Rect::new(10, 10, 30, 30), &fg_data);
    let mut fg = Layer::new("Foreground", LayerContent::Raster(fg_surf));
    fg.visible = true;
    doc.layers.push(fg);

    let exported = export(&doc, "test.psd", &ExportOptions::default()).expect("export");
    let bytes = exported.bytes;

    let cmd_len = u32::from_be_bytes(bytes[26..30].try_into().unwrap()) as usize;
    let res_pos = 30 + cmd_len;
    let res_len = u32::from_be_bytes(bytes[res_pos..res_pos + 4].try_into().unwrap()) as usize;
    let lm_pos = res_pos + 4 + res_len;
    let lm_len = u32::from_be_bytes(bytes[lm_pos..lm_pos + 4].try_into().unwrap()) as usize;
    let li_pos = lm_pos + 4;

    // Simulate Photoshop's 16-bit format: an empty/compatibility layer info section (count = 0)
    // before the global Lr16 block (#4928).
    let mut modified = bytes;
    let new_lm_len = (lm_len + 4) as u32;
    modified[lm_pos..lm_pos + 4].copy_from_slice(&new_lm_len.to_be_bytes());
    modified[li_pos..li_pos + 4].copy_from_slice(&4u32.to_be_bytes());
    modified.splice(li_pos + 4..li_pos + 4, [0u8, 0, 0, 0]);

    let imported = import("test.psd", &modified).expect("import").document;

    // Must import the 16-bit layers from Lr16 ("Background" and "Foreground").
    assert_eq!(imported.layers.len(), 2);
    assert_eq!(imported.layers[0].name, "Background");
    assert_eq!(imported.layers[1].name, "Foreground");
    assert!(imported.layers[0].visible);
    assert!(imported.layers[1].visible);
    assert!(imported.layers[0].surface().unwrap().tile_count() > 0);
    assert!(imported.layers[1].surface().unwrap().tile_count() > 0);
}

fn framed(children: Vec<photocraft_doc::Layer>, stroke: Option<photocraft_doc::ShapeStroke>) -> photocraft_doc::Layer {
    let mut g = photocraft_doc::Layer::group("frame", children);
    g.frame = Some(Box::new(photocraft_doc::Frame {
        path: photocraft_vector::shapes::rect(0.0, 0.0, 1.0, 1.0),
        transform: photocraft_geom::Affine { m: [6.0, 0.0, 0.0, 6.0, 1.0, 1.0] },
        stroke,
    }));
    g
}

#[test]
fn frame_children_keep_their_links() {
    use photocraft_doc::{Document, Layer, LayerContent, Size};
    let mut d = Document::new("l", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let fmt = d.pixel_format();
    let mut a = Layer::raster("a", fmt);
    a.link_group = Some(5);
    let b = Layer::raster("b", fmt);
    let mut outside = Layer::raster("outside", fmt);
    outside.link_group = Some(5);
    d.layers = vec![framed(vec![a, b], Some(photocraft_doc::ShapeStroke::default())), outside].into();
    let back = roundtrip(&d);
    let LayerContent::Group(g) = &back.layers[0].content else { panic!("frame is not a group") };
    let names: Vec<_> = g.children.iter().map(|l| (l.name.as_str(), l.link_group)).collect();
    assert_eq!(names, [("a", Some(5)), ("b", None)]);
    assert_eq!(back.layers[0].link_group, None);
    assert_eq!(back.layers[1].link_group, Some(5));
}

#[test]
fn frame_stroke_exports_its_pixels() {
    use photocraft_doc::{Document, Layer, Size};
    let mut d = Document::new("s", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let fmt = d.pixel_format();
    let stroke = photocraft_doc::ShapeStroke { width: 2.0, ..Default::default() };
    d.layers = vec![framed(vec![Layer::raster("a", fmt)], Some(stroke))].into();
    let r = export(&d, "x.psd", &ExportOptions::default()).unwrap();
    let f = PsdFile::from_bytes(&r.bytes).unwrap();
    let rec = f.layers().iter().find(|r| r.name() == "Frame Stroke").expect("stroke record");
    assert!(!rec.rect.is_empty(), "the border has no pixels: {:?}", rec.rect);
}

/// Invalidating an imported frame must not restore it from its preserved PSD metadata.
#[test]
fn an_invalidated_frame_stays_removed_after_psd_roundtrip() {
    use photocraft_doc::{Document, Layer, Size};

    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut doc = Document::new("frame", Size::new(8, 8), ColorMode::Rgb, depth);
        doc.layers = vec![framed(vec![Layer::raster("image", doc.pixel_format())], None)].into();
        let mut imported = roundtrip(&doc);
        let frame = &mut imported.layers[0];
        assert!(frame.frame.is_some(), "{depth:?}: the frame must first survive import");
        assert!(frame.psd_blocks.iter().any(|(key, _)| key == b"pcFr"));
        frame.frame = None;

        let exported = export(&imported, "invalidated.psd", &ExportOptions::default()).unwrap();
        let psd = PsdFile::from_bytes(&exported.bytes).unwrap();
        assert!(psd.layers().iter().all(|layer| layer.block(b"pcFr").is_none()), "{depth:?}: stale frame metadata was exported");
        let reopened = import("invalidated.psd", &exported.bytes).unwrap().document;
        assert!(reopened.layers[0].frame.is_none(), "{depth:?}: the obsolete frame was restored");
        assert!(reopened.layers[0].is_group());
        assert_eq!(reopened.layers[0].children().unwrap().len(), 1);
    }
}

/// A Shape Burst gradient stroke survives a PSD save and load with its style (#14999).
#[test]
fn shape_burst_stroke_gradient_roundtrips() {
    use photocraft_doc::*;
    let mut d = gen_doc(ColorMode::Rgb, SampleType::U8, Features::PIXELS);
    let gradient = Gradient { style: GradientStyle::ShapeBurst, reverse: true, ..Gradient::default() };
    d.layers[1].effects.items = vec![Effect::Stroke(StrokeFx {
        common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0),
        size: 6.0,
        position: StrokePosition::Outside,
        paint: FxPaint::Gradient(gradient),
        overprint: false,
        fill: Default::default(),
    })];
    let back = roundtrip(&d);
    let Effect::Stroke(st) = &back.layers[1].effects.items[0] else { panic!("stroke lost") };
    let FxPaint::Gradient(g) = &st.paint else { panic!("gradient lost") };
    assert_eq!(g.style, GradientStyle::ShapeBurst);
    assert!(g.reverse);
}

/// #17243: a generative layer keeps its prompt and every variation through a PSD, and shows the
/// one it showed; a reader that doesn't know PhotoCraft's block sees the pixel layer it shows.
#[test]
fn a_generative_layer_keeps_its_prompt_and_variations() {
    use photocraft_doc::{Document, Generative, Layer, Size};
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    let same = |a: &Surface, b: &Surface| {
        let r = a.content_bounds().union(&b.content_bounds());
        a.content_bounds() == b.content_bounds() && a.to_interleaved(r) == b.to_interleaved(r) && a.default_pixel() == b.default_pixel()
    };
    for (mode, depth) in
        [(ColorMode::Rgb, SampleType::U8), (ColorMode::Rgb, SampleType::U16), (ColorMode::Rgb, SampleType::F32), (ColorMode::Grayscale, SampleType::U8)]
    {
        let mut d = Document::new("g", Size::new(64, 48), mode, depth);
        let fmt = d.pixel_format();
        let variation = |r: Rect, rgba: [f32; 4]| {
            let mut v = Surface::new(fmt);
            v.fill_rect(r, &photocraft_raster::from_rgba(&fmt, rgba));
            v
        };
        // Different areas and colours, one half transparent, so each variation is told apart. The
        // last is an opaque colour everywhere: no pixels of its own, only a default pixel.
        let variations = vec![
            variation(Rect::new(8, 8, 40, 30), [1.0, 0.2, 0.2, 1.0]),
            variation(Rect::new(10, 6, 44, 32), [0.2, 0.9, 0.3, 0.5]),
            variation(Rect::new(4, 12, 36, 40), [0.1, 0.2, 1.0, 1.0]),
            Surface::with_default(fmt, &photocraft_raster::from_rgba(&fmt, [0.3, 0.6, 0.9, 1.0])),
        ];
        let mut g = Generative::new("a red ball on the grass", variations.clone());
        g.selected = 1;
        let mut layer = Layer::raster("a red ball on the grass", fmt);
        *layer.surface_mut().unwrap() = variations[1].clone();
        layer.generative = Some(std::sync::Arc::new(g));
        d.layers = vec![layer].into();

        let back = roundtrip(&d);
        let l = &back.layers[0];
        let g = l.generative.as_deref().unwrap_or_else(|| panic!("{mode:?} {depth:?}: the variations were dropped"));
        assert_eq!(g.prompt, "a red ball on the grass", "{mode:?} {depth:?}");
        assert_eq!(g.selected, 1, "{mode:?} {depth:?}");
        assert_eq!(g.variations.len(), 4, "{mode:?} {depth:?}");
        for (i, (a, b)) in variations.iter().zip(&g.variations).enumerate() {
            assert!(same(a, b), "{mode:?} {depth:?}: variation {i} changed");
        }
        assert!(same(l.surface().unwrap(), &variations[1]), "{mode:?} {depth:?}: the layer shows the variation it showed");
        assert!(l.psd_blocks.iter().all(|(k, _)| k != b"pcGn"), "{mode:?} {depth:?}: the block became the field");

        // Saved again after Rasterize (the field cleared), the file has no variations left.
        let mut flat = back.clone();
        flat.layers[0].generative = None;
        let again = roundtrip(&flat);
        assert!(again.layers[0].generative.is_none(), "{mode:?} {depth:?}: stale variations came back");
    }
}

/// A document holding one generative layer (#17243) that shows the first of `variations`.
fn generative_doc(size: photocraft_doc::Size, variations: Vec<photocraft_raster::Surface>) -> photocraft_doc::Document {
    use photocraft_doc::{Document, Generative, Layer};
    let mut d = Document::new("g", size, ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("a cloud", variations[0].format());
    *layer.surface_mut().unwrap() = variations[0].clone();
    layer.generative = Some(std::sync::Arc::new(Generative::new("a cloud", variations)));
    d.layers = vec![layer].into();
    d
}

/// A variation filled with `rgba` over `r`, in `fmt`.
fn generative_variation(fmt: photocraft_color::PixelFormat, r: photocraft_geom::Rect, rgba: [f32; 4]) -> photocraft_raster::Surface {
    let mut v = photocraft_raster::Surface::new(fmt);
    v.fill_rect(r, &photocraft_raster::from_rgba(&fmt, rgba));
    v
}

/// #17243: a generative layer whose pixels have no alpha is saved with alpha, as every PSD layer
/// is; its variations are saved in that same format, so they read back. Outside its pixels the
/// layer shows opaque black (its all-zero default without alpha), and reopens showing it.
#[test]
fn a_generative_layer_without_alpha_keeps_its_variations() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let opaque = PixelFormat { alpha: false, ..PixelFormat::RGBA8 };
    let variations = vec![
        generative_variation(opaque, Rect::new(4, 4, 20, 20), [1.0, 0.0, 0.0, 1.0]),
        generative_variation(opaque, Rect::new(6, 2, 24, 18), [0.0, 0.0, 1.0, 1.0]),
    ];
    let d = generative_doc(photocraft_doc::Size::new(32, 24), variations.clone());
    let back = roundtrip(&d);
    let l = &back.layers[0];
    let g = l.generative.as_deref().expect("the variations were kept");
    let format = l.surface().unwrap().format();
    for (i, (a, b)) in variations.iter().zip(&g.variations).enumerate() {
        let a = a.convert(format);
        let r = a.content_bounds().union(&b.content_bounds());
        assert_eq!(a.to_interleaved(r), b.to_interleaved(r), "variation {i}");
    }
    let shown = l.surface().unwrap();
    assert_eq!(shown.rgba(0, 0), [0.0, 0.0, 0.0, 1.0], "the layer reopens black outside its pixels");
    assert_eq!(shown.rgba(30, 22), [0.0, 0.0, 0.0, 1.0], "to the canvas edge");
    assert_eq!(shown.rgba(10, 10), [1.0, 0.0, 0.0, 1.0], "and shows its pixels");
}

/// #17243: what a PSD keeps of a generative layer doesn't depend on which variation it shows: a
/// hidden variation far larger than the canvas and than the one showing reads back.
#[test]
fn a_hidden_variation_larger_than_the_canvas_reads_back() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let small = generative_variation(PixelFormat::RGBA8, Rect::new(4, 4, 12, 12), [1.0, 0.0, 0.0, 1.0]);
    let large = generative_variation(PixelFormat::RGBA8, Rect::new(-100, -80, 300, 260), [0.0, 0.0, 1.0, 1.0]);
    let d = generative_doc(photocraft_doc::Size::new(32, 24), vec![small, large.clone()]);
    let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
    assert!(r.warnings.iter().all(|w| !w.contains("generative")), "{:?}", r.warnings);
    let imp = import("x.psd", &r.bytes).expect("import");
    let g = imp.document.layers[0].generative.as_deref().unwrap_or_else(|| panic!("the variations were dropped: {:?}", imp.warnings));
    assert_eq!(g.variations[1].content_bounds(), large.content_bounds());
}

/// #17243: a generative layer a PSD can't take back whole (more variations than a block holds)
/// is saved as the pixels it shows, and the save says so instead of writing a block that would
/// be dropped on opening.
#[test]
fn too_many_variations_are_not_saved_silently() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let one = generative_variation(PixelFormat::RGBA8, Rect::new(4, 4, 12, 12), [1.0, 0.0, 0.0, 1.0]);
    let d = generative_doc(photocraft_doc::Size::new(32, 24), vec![one; 1025]);
    let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
    assert!(r.warnings.iter().any(|w| w.contains("generative variations were not saved")), "{:?}", r.warnings);
    let file = PsdFile::from_bytes(&r.bytes).expect("parse");
    assert!(file.layers().iter().all(|rec| rec.block(b"pcGn").is_none()), "no block is written");
}

/// #17243: a `pcGn` block of a later version, which this PhotoCraft can't read, stays in the
/// layer's blocks through open and save, as any block it doesn't know does.
#[test]
fn a_later_generative_block_survives_a_round_trip() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let mut d =
        generative_doc(photocraft_doc::Size::new(32, 24), vec![generative_variation(PixelFormat::RGBA8, Rect::new(4, 4, 12, 12), [1.0, 0.0, 0.0, 1.0])]);
    let later = vec![0, 0, 0, 99, 1, 2, 3, 4];
    d.layers[0].generative = None;
    d.layers[0].psd_blocks.push((*b"pcGn", std::sync::Arc::new(later.clone())));
    let once = roundtrip(&d);
    let kept = |doc: &photocraft_doc::Document| doc.layers[0].psd_blocks.iter().find(|(k, _)| k == b"pcGn").map(|(_, data)| data.to_vec());
    assert_eq!(kept(&once).as_deref(), Some(later.as_slice()), "opening keeps it");
    assert!(once.layers[0].generative.is_none());
    assert_eq!(kept(&roundtrip(&once)).as_deref(), Some(later.as_slice()), "saving keeps it");
}

/// #17243: opening a PSD charges a generative layer's variations to the import budget, before
/// any is inflated: each is a surface of its own, however well it compresses.
#[test]
fn the_import_budget_counts_generative_variations() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let one = generative_variation(PixelFormat::RGBA8, Rect::new(0, 0, 600, 500), [1.0, 0.0, 0.0, 1.0]);
    let with = generative_doc(photocraft_doc::Size::new(600, 500), vec![one; 8]);
    let mut without = with.clone();
    without.layers[0].generative = None;
    let estimate = |d: &photocraft_doc::Document| {
        let r = export(d, "x.psd", &ExportOptions::default()).expect("export");
        estimate_psd_memory(&PsdFile::from_bytes(&r.bytes).expect("parse")).expect("estimate")
    };
    let (plain, generative) = (estimate(&without), estimate(&with));
    // Eight variations of 600 × 500 RGBA8 pixels hold at least 8 × 1.2 MB of tiles.
    assert!(generative.tile_bytes >= plain.tile_bytes + 8 * 600 * 500 * 4, "{plain:?} vs {generative:?}");
}

/// #17243: a `pcGn` block whose variations are in another format than the layer's (saved from a
/// 16-bit layer, found on an 8-bit one) is not read, so the import budget doesn't charge it
/// either: the file opens as the pixels it shows instead of being refused for memory it would
/// never use.
#[test]
fn the_import_budget_skips_variations_the_layer_cannot_read() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let wide = PixelFormat { sample: SampleType::U16, ..PixelFormat::RGBA8 };
    let deep = generative_doc(photocraft_doc::Size::new(600, 500), vec![generative_variation(wide, Rect::new(0, 0, 600, 500), [1.0, 0.0, 0.0, 1.0]); 8]);
    let mut deep16 = deep.clone();
    deep16.depth = SampleType::U16;
    let r = export(&deep16, "x.psd", &ExportOptions::default()).expect("export");
    let file = PsdFile::from_bytes(&r.bytes).expect("parse");
    let block = file.layers().iter().find_map(|rec| rec.block(b"pcGn").map(|b| b.data.to_vec())).expect("the 16-bit block");

    let small = generative_variation(PixelFormat::RGBA8, Rect::new(0, 0, 600, 500), [1.0, 0.0, 0.0, 1.0]);
    let mut plain = generative_doc(photocraft_doc::Size::new(600, 500), vec![small]);
    plain.layers[0].generative = None;
    let mut grafted = plain.clone();
    grafted.layers[0].psd_blocks.push((*b"pcGn", std::sync::Arc::new(block)));
    let estimate = |d: &photocraft_doc::Document| {
        let r = export(d, "x.psd", &ExportOptions::default()).expect("export");
        estimate_psd_memory(&PsdFile::from_bytes(&r.bytes).expect("parse")).expect("estimate")
    };
    let (without, with) = (estimate(&plain), estimate(&grafted));
    assert_eq!(with.tile_bytes, without.tile_bytes, "{without:?} vs {with:?}");
}

/// #17243: a generative layer showing a variation that is one colour everywhere (only a default
/// pixel, no pixels of its own) reopens showing that colour over the canvas, not clear.
#[test]
fn a_generative_layer_showing_a_default_only_variation_reopens_showing_it() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let fmt = PixelFormat::RGBA8;
    let red = generative_variation(fmt, Rect::new(4, 4, 12, 12), [1.0, 0.0, 0.0, 1.0]);
    let blue = photocraft_raster::Surface::with_default(fmt, &[0.0, 0.0, 1.0, 1.0]);
    let mut d = generative_doc(photocraft_doc::Size::new(32, 24), vec![red, blue.clone()]);
    if let Some(g) = d.layers[0].generative.as_mut() {
        std::sync::Arc::make_mut(g).selected = 1;
    }
    *d.layers[0].surface_mut().unwrap() = blue;
    let back = roundtrip(&d);
    let shown = back.layers[0].surface().unwrap();
    for (x, y) in [(0, 0), (16, 12), (31, 23)] {
        let px = shown.to_interleaved(Rect::new(x, y, x + 1, y + 1));
        assert_eq!(px, vec![0, 0, 255, 255], "({x}, {y}) shows the variation's colour");
    }
    assert_eq!(back.layers[0].generative.as_deref().map(|g| g.selected), Some(1));
}

/// #17243: a generative layer showing a colour outside its pixels, with a pixel so far off the
/// canvas that the canvas and its pixels would span more than a layer may, is saved showing the
/// canvas as it is (with a warning) rather than as an empty layer; its variation keeps that pixel.
#[test]
fn a_default_with_pixels_far_off_the_canvas_reopens_showing_it() {
    use photocraft_color::PixelFormat;
    use photocraft_geom::Rect;
    let fmt = PixelFormat::RGBA8;
    let mut shown = photocraft_raster::Surface::with_default(fmt, &[0.0, 0.0, 1.0, 1.0]);
    shown.fill_rect(Rect::new(400_000, 0, 400_001, 1), &[1.0, 0.0, 0.0, 1.0]);
    let d = generative_doc(photocraft_doc::Size::new(16, 16), vec![shown.clone()]);
    let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
    assert!(r.warnings.iter().any(|w| w.contains("past the canvas")), "{:?}", r.warnings);
    let back = import("x.psd", &r.bytes).expect("import").document;
    let l = &back.layers[0];
    let px = l.surface().unwrap();
    for (x, y) in [(0, 0), (15, 15)] {
        assert_eq!(px.to_interleaved(Rect::new(x, y, x + 1, y + 1)), vec![0, 0, 255, 255], "({x}, {y}) shows the colour");
    }
    let g = l.generative.as_deref().expect("the variation was kept");
    assert!(g.variations[0].content_bounds().contains_rect(&Rect::new(400_000, 0, 400_001, 1)), "with its far pixel");
}
