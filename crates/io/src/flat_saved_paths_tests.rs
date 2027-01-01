use craft_psd::ImageResource;
use craft_psd::tiff::{resources_from_bytes, resources_to_bytes};
use photocraft_codecs::{self as codecs, ChannelLayout, Format, Image, SampleType as CSample};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, ClippingPath, Document, Layer, LayerContent, MeasurementScale, NamedPath, Path, Subpath};
use photocraft_geom::{Rect, Size};
use photocraft_raster::{Interrupt, Surface};

use super::{export_flat, export_flat_with_renderer, import_flat};
use crate::renderer::CpuRenderer;
use crate::{ExportOptions, vector_map};

fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    Path::new(vec![Subpath::polygon(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])])
}

fn named_path(name: &str, path: Path) -> NamedPath {
    NamedPath { name: name.into(), path, psd_raw: None, symmetry: None }
}

fn painted_doc(w: u32, h: u32) -> Document {
    let mut doc = Document::new("paths-test", Size::new(w, h), ColorMode::Rgb, SampleType::U8);
    let mut s = Surface::new(PixelFormat::RGBA8);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(x * 7 % 256) as f32 / 255.0, (y * 11 % 256) as f32 / 255.0, 0.4, 1.0]);
        }
    }
    s.write_region(Rect::from_xywh(0, 0, w, h), &px);
    let mut bg = Layer::new("Background", LayerContent::Raster(s));
    bg.locks.transparency = true;
    bg.locks.position = true;
    doc.layers.push(bg);
    doc
}

fn doc_with_all_paths() -> Document {
    let mut doc = painted_doc(64, 48);
    doc.paths.push(named_path("Subject", rect_path(8.0, 6.0, 40.0, 30.0)));
    doc.paths.push(named_path("Accent", rect_path(20.0, 12.0, 56.0, 42.0)));
    doc.work_path = Some(rect_path(4.0, 4.0, 24.0, 20.0));
    doc.clipping_path = Some(ClippingPath { name: "Subject".into(), flatness: 2.5 });
    doc
}

fn assert_paths_close(actual: &Path, expected: &Path) {
    assert_eq!(actual.subpaths.len(), expected.subpaths.len());
    for (a, e) in actual.subpaths.iter().zip(&expected.subpaths) {
        assert_eq!(a.closed, e.closed);
        assert_eq!(a.knots.len(), e.knots.len());
        for (ak, ek) in a.knots.iter().zip(&e.knots) {
            assert!((ak.anchor.x - ek.anchor.x).abs() < 0.01, "x mismatch: {} vs {}", ak.anchor.x, ek.anchor.x);
            assert!((ak.anchor.y - ek.anchor.y).abs() < 0.01, "y mismatch: {} vs {}", ak.anchor.y, ek.anchor.y);
        }
    }
}

fn assert_all_paths_match(opened: &Document, expected: &Document) {
    let names: Vec<&str> = opened.paths.iter().map(|p| p.name.as_str()).collect();
    let expected_names: Vec<&str> = expected.paths.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, expected_names);
    for (a, e) in opened.paths.iter().zip(&expected.paths) {
        assert_paths_close(&a.path, &e.path);
    }
    match (&opened.work_path, &expected.work_path) {
        (Some(a), Some(e)) => assert_paths_close(a, e),
        (None, None) => {}
        (a, e) => panic!("work_path mismatch: {a:?} vs {e:?}"),
    }
    match (&opened.clipping_path, &expected.clipping_path) {
        (Some(a), Some(e)) => {
            assert_eq!(a.name, e.name);
            assert!((a.flatness - e.flatness).abs() < 1e-4, "flatness mismatch: {} vs {}", a.flatness, e.flatness);
        }
        (None, None) => {}
        (a, e) => panic!("clipping_path mismatch: {a:?} vs {e:?}"),
    }
}

fn encode_with_resources(format: Format, w: u32, h: u32, raw_resources: Vec<u8>) -> Vec<u8> {
    let mut img = Image::new(w, h, ChannelLayout::Rgb, CSample::U8).unwrap();
    for (i, b) in img.data_mut().iter_mut().enumerate() {
        *b = ((i * 13) % 251) as u8;
    }
    img.meta.photoshop_resources = Some(raw_resources);
    codecs::encode(&img, format, &codecs::EncodeOptions::default()).unwrap()
}

fn clipping_resource_with_fill_rule(name: &str, flatness: f32) -> Vec<u8> {
    let mut data = craft_psd::path::clipping_path_resource(name, flatness);
    // Reference app appends `00 01` after the 4-byte 16.16 big-endian flatness.
    data.extend_from_slice(&[0x00, 0x01]);
    data
}

#[test]
fn flat_tiff_and_jpeg_round_trip_saved_paths_work_path_and_clipping_path() {
    let doc = doc_with_all_paths();
    let opts = ExportOptions::default();

    for format in [Format::Tiff, Format::Jpeg] {
        // CPU branch
        let cpu = export_flat(&doc, format, &opts).unwrap();
        let reopened_cpu = import_flat("cpu", &cpu.bytes).unwrap().document;
        assert_all_paths_match(&reopened_cpu, &doc);

        // Verify resource ids in the encoded file.
        let decoded = codecs::decode(&cpu.bytes).unwrap();
        let raw = decoded.meta.photoshop_resources.as_deref().expect("path resources written");
        let (res, _) = resources_from_bytes(raw).unwrap();
        let ids: Vec<u16> = res.iter().map(|r| r.id).collect();
        assert!(ids.contains(&2000), "{format:?} missing 2000: {ids:?}");
        assert!(ids.contains(&2001), "{format:?} missing 2001: {ids:?}");
        assert!(ids.contains(&vector_map::WORK_PATH), "{format:?} missing 1025: {ids:?}");
        assert!(ids.contains(&vector_map::CLIPPING_PATH), "{format:?} missing 2999: {ids:?}");

        // Custom BandRenderer branch
        let mut renderer = CpuRenderer;
        let rendered = export_flat_with_renderer(&doc, format, &opts, &Interrupt::NONE, Some(&mut renderer)).unwrap();
        let reopened_rendered = import_flat("rendered", &rendered.bytes).unwrap().document;
        assert_all_paths_match(&reopened_rendered, &doc);
    }
}

#[test]
fn reference_clipping_path_with_trailing_bytes_opens_and_round_trips() {
    let (w, h) = (64, 48);
    let p0 = rect_path(6.0, 6.0, 32.0, 24.0);
    let p1 = rect_path(16.0, 10.0, 58.0, 40.0);
    let wp = rect_path(2.0, 2.0, 14.0, 14.0);

    let mut r0 = ImageResource::new(2000, vector_map::path_to_records(&p0, w, h).to_bytes());
    r0.name = b"First".to_vec();
    let mut r1 = ImageResource::new(2001, vector_map::path_to_records(&p1, w, h).to_bytes());
    r1.name = b"Second".to_vec();
    let r_wp = ImageResource::new(vector_map::WORK_PATH, vector_map::path_to_records(&wp, w, h).to_bytes());
    let clip_payload = clipping_resource_with_fill_rule("Second", 1.75);
    let r_clip = ImageResource::new(vector_map::CLIPPING_PATH, clip_payload.clone());

    let raw = resources_to_bytes(&[r0, r1, r_wp, r_clip]).unwrap();

    for format in [Format::Tiff, Format::Jpeg] {
        let bytes = encode_with_resources(format, w, h, raw.clone());
        let mut opened = import_flat("ref", &bytes).unwrap().document;
        let names: Vec<&str> = opened.paths.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["First", "Second"]);
        assert_paths_close(&opened.paths[0].path, &p0);
        assert_paths_close(&opened.paths[1].path, &p1);
        assert_paths_close(opened.work_path.as_ref().expect("work path"), &wp);
        let clip = opened.clipping_path.as_ref().expect("clipping path");
        assert_eq!(clip.name, "Second");
        assert!((clip.flatness - 1.75).abs() < 1e-4);

        // Re-save without editing clipping path: resource 2999 must not be dropped, and preserves `00 01`.
        let resaved = export_flat(&opened, format, &ExportOptions::default()).unwrap();
        let decoded = codecs::decode(&resaved.bytes).unwrap();
        let (res, _) = resources_from_bytes(decoded.meta.photoshop_resources.as_deref().unwrap()).unwrap();
        let saved_2999 = res.iter().find(|r| r.id == vector_map::CLIPPING_PATH).expect("preserved 2999");
        assert_eq!(saved_2999.data, clip_payload);

        // Edit flatness and re-save: new flatness survives round-trip and keeps trailing `00 01`.
        opened.clipping_path.as_mut().unwrap().flatness = 4.25;
        let edited = export_flat(&opened, format, &ExportOptions::default()).unwrap();
        let reopened = import_flat("edited", &edited.bytes).unwrap().document;
        let edited_clip = reopened.clipping_path.as_ref().expect("edited clipping path");
        assert_eq!(edited_clip.name, "Second");
        assert!((edited_clip.flatness - 4.25).abs() < 1e-4);
    }
}

#[test]
fn decoded_pixels_are_identical_with_and_without_clipping_path() {
    let with_clip = doc_with_all_paths();
    let mut without_clip = with_clip.clone();
    without_clip.clipping_path = None;

    for format in [Format::Tiff, Format::Jpeg] {
        let a = export_flat(&with_clip, format, &ExportOptions::default()).unwrap();
        let b = export_flat(&without_clip, format, &ExportOptions::default()).unwrap();

        let da = import_flat("a", &a.bytes).unwrap().document;
        let db = import_flat("b", &b.bytes).unwrap().document;
        let bounds = da.bounds();
        let px_a = da.layers[0].surface().unwrap().read_region(bounds);
        let px_b = db.layers[0].surface().unwrap().read_region(bounds);
        assert_eq!(px_a, px_b, "{format:?} pixels differed with vs without clipping path");
    }
}

#[test]
fn no_paths_writes_no_path_resources_and_preserves_guides_channels_and_scale() {
    let plain = painted_doc(32, 24);
    for format in [Format::Tiff, Format::Jpeg] {
        let out = export_flat(&plain, format, &ExportOptions::default()).unwrap();
        let decoded = codecs::decode(&out.bytes).unwrap();
        if let Some(raw) = decoded.meta.photoshop_resources.as_deref() {
            let (res, _) = resources_from_bytes(raw).unwrap();
            assert!(
                !res.iter().any(|r| vector_map::SAVED_PATHS.contains(&r.id) || r.id == vector_map::WORK_PATH || r.id == vector_map::CLIPPING_PATH),
                "{format:?} unexpectedly wrote path resources"
            );
        }
        let reopened = import_flat("plain", &out.bytes).unwrap().document;
        assert!(reopened.paths.is_empty());
        assert!(reopened.work_path.is_none());
        assert!(reopened.clipping_path.is_none());
    }

    // Guides (1032) alongside paths on opening in both TIFF and JPEG.
    let mut guide_doc = doc_with_all_paths();
    guide_doc.guides.horizontal.push(12.0);
    guide_doc.guides.vertical.push(24.0);
    let mut resources = vec![ImageResource::new(1032, crate::psd_export::guides_resource(&guide_doc))];
    resources.extend(crate::psd_export::path_resources(&guide_doc, &mut Vec::new()));
    let raw = resources_to_bytes(&resources).unwrap();
    for format in [Format::Tiff, Format::Jpeg] {
        let bytes = encode_with_resources(format, 64, 48, raw.clone());
        let opened = import_flat("guides+paths", &bytes).unwrap().document;
        assert_eq!(opened.guides.horizontal, vec![12.0]);
        assert_eq!(opened.guides.vertical, vec![24.0]);
        assert_all_paths_match(&opened, &guide_doc);
    }

    // Extra channels and measurement scale in a flat TIFF alongside paths.
    let mut rich = doc_with_all_paths();
    let mut alpha_surface = Surface::new(PixelFormat::GRAY8);
    alpha_surface.write_region(Rect::from_xywh(0, 0, 64, 48), &vec![0.5; 64 * 48]);
    rich.channels.push(AlphaChannel::new("Mask 1", alpha_surface));
    rich.measurement.scale = MeasurementScale { pixel_length: 10.0, logical_length: 2.5, units: "cm".into() };

    let tiff = export_flat(&rich, Format::Tiff, &ExportOptions::default()).unwrap();
    let reopened = import_flat("rich.tif", &tiff.bytes).unwrap().document;
    assert_eq!(reopened.channels.len(), 1);
    assert_eq!(reopened.channels[0].name, "Mask 1");
    assert_eq!(reopened.measurement.scale, rich.measurement.scale);
    assert_all_paths_match(&reopened, &rich);
}

#[test]
fn damaged_or_truncated_resource_block_does_not_stop_opening() {
    let (w, h) = (32, 24);
    let valid_path = rect_path(4.0, 4.0, 20.0, 16.0);
    let mut valid_res = ImageResource::new(2001, vector_map::path_to_records(&valid_path, w, h).to_bytes());
    valid_res.name = b"Good".to_vec();

    // Case 1: Truncated 8BIM block.
    let truncated = b"8BIM\x07\xd0\x00\x00\x00\x00\x00\x40\x01\x02\x03".to_vec();

    // Case 2: Valid 8BIM container with damaged path payloads + one valid saved path.
    let damaged_saved = ImageResource::new(2000, vec![0x00, 0x06, 0x00]); // too short for 26-byte path record
    let damaged_work = ImageResource::new(vector_map::WORK_PATH, vec![0xff; 7]);
    let damaged_clip = ImageResource::new(vector_map::CLIPPING_PATH, vec![20, b'a', b'b']); // truncated Pascal string
    let mixed = resources_to_bytes(&[damaged_saved, valid_res, damaged_work, damaged_clip]).unwrap();

    for format in [Format::Tiff, Format::Jpeg] {
        let bytes_trunc = encode_with_resources(format, w, h, truncated.clone());
        let doc_trunc = import_flat("trunc", &bytes_trunc).unwrap().document;
        assert_eq!(doc_trunc.size, Size::new(w, h));
        assert!(doc_trunc.paths.is_empty());

        let bytes_mixed = encode_with_resources(format, w, h, mixed.clone());
        let doc_mixed = import_flat("mixed", &bytes_mixed).unwrap().document;
        assert_eq!(doc_mixed.size, Size::new(w, h));
        let good = doc_mixed.paths.iter().find(|p| p.name == "Good").expect("valid path kept");
        assert_paths_close(&good.path, &valid_path);
        assert!(doc_mixed.clipping_path.is_none());
    }
}

#[test]
fn layered_tiff_keeps_its_paths() {
    let mut doc = doc_with_all_paths();
    let mut top = Surface::new(PixelFormat::RGBA8);
    top.write_region(Rect::from_xywh(0, 0, 16, 16), &vec![1.0; 16 * 16 * 4]);
    doc.layers.push(Layer::new("Top", LayerContent::Raster(top)));

    let opts = ExportOptions { tiff_layers: true, ..Default::default() };
    let saved = crate::export(&doc, "layered.tif", &opts).unwrap();
    let reopened = import_flat("layered.tif", &saved.bytes).unwrap().document;
    assert_eq!(reopened.layers.len(), 2);
    assert_all_paths_match(&reopened, &doc);
}

#[test]
fn png_and_exports_without_metadata_write_no_paths() {
    let doc = doc_with_all_paths();

    // PNG holds no paths.
    let png = export_flat(&doc, Format::Png, &ExportOptions::default()).unwrap();
    let reopened_png = import_flat("out.png", &png.bytes).unwrap().document;
    assert!(reopened_png.paths.is_empty());
    assert!(reopened_png.work_path.is_none());
    assert!(reopened_png.clipping_path.is_none());

    // Exports without metadata keep today's behaviour (no path resources).
    let no_meta = ExportOptions { encode: codecs::EncodeOptions { embed_metadata: false, ..Default::default() }, ..Default::default() };
    for format in [Format::Tiff, Format::Jpeg] {
        let out = export_flat(&doc, format, &no_meta).unwrap();
        let reopened = import_flat("nometa", &out.bytes).unwrap().document;
        assert!(reopened.paths.is_empty(), "{format:?} wrote paths with embed_metadata=false");
        assert!(reopened.work_path.is_none(), "{format:?} wrote work_path with embed_metadata=false");
        assert!(reopened.clipping_path.is_none(), "{format:?} wrote clipping_path with embed_metadata=false");
    }
}

fn exif_app1_with_orientation(orientation: u16) -> Vec<u8> {
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&274u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&0u16.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());

    let payload_len = 6 + tiff.len();
    let seg_len = u16::try_from(payload_len + 2).unwrap();
    let mut seg = Vec::with_capacity(2 + 2 + payload_len);
    seg.extend_from_slice(&[0xFF, 0xE1]);
    seg.extend_from_slice(&seg_len.to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(&tiff);
    seg
}

#[test]
fn jpeg_with_exif_orientation_keeps_no_paths_behavior_when_turned() {
    let doc = doc_with_all_paths();
    let raw = resources_to_bytes(&crate::psd_export::path_resources(&doc, &mut Vec::new())).unwrap();
    let base_jpeg = encode_with_resources(Format::Jpeg, 64, 48, raw);
    assert_eq!(&base_jpeg[..2], &[0xFF, 0xD8]);

    let app1 = exif_app1_with_orientation(6);
    let mut rotated_jpeg = Vec::with_capacity(base_jpeg.len() + app1.len());
    rotated_jpeg.extend_from_slice(&base_jpeg[..2]);
    rotated_jpeg.extend_from_slice(&app1);
    rotated_jpeg.extend_from_slice(&base_jpeg[2..]);

    // Default import (`ignore_rotation = false`) turns pixels upright (48x64) and keeps existing no-path behavior.
    let turned = import_flat_result("rot6.jpg", &rotated_jpeg);
    assert!(turned.warnings.iter().any(|w| w.contains("turned upright")), "{:?}", turned.warnings);
    let turned = turned.document;
    assert_eq!(turned.size, Size::new(48, 64));
    assert!(turned.paths.is_empty());
    assert!(turned.work_path.is_none());
    assert!(turned.clipping_path.is_none());

    // With `ignore_rotation = true`, pixels stay in stored orientation (64x48) and paths import normally.
    let kept = super::import_flat_with_options(
        "rot6-kept.jpg",
        &rotated_jpeg,
        &crate::ImportOptions { ignore_rotation: true, ..Default::default() },
        &Interrupt::NONE,
    )
    .unwrap()
    .document;
    assert_eq!(kept.size, Size::new(64, 48));
    assert_all_paths_match(&kept, &doc);
}

fn import_flat_result(name: &str, bytes: &[u8]) -> crate::ImportResult {
    super::import_flat_with_options(name, bytes, &crate::ImportOptions::default(), &Interrupt::NONE).unwrap()
}

/// A little-endian 8-bit gray TIFF, `w` × `h`, with `orientation` and the Photoshop image
/// resources `resources` (tag 34377). With `extra`, each pixel also has one unspecified extra
/// sample, so the file opens by the whole-image route.
fn gray_tiff(w: u32, h: u32, orientation: u16, resources: &[u8], extra: bool) -> Vec<u8> {
    let samples = if extra { 2u32 } else { 1 };
    let mut f = Vec::new();
    f.extend_from_slice(b"II");
    f.extend_from_slice(&42u16.to_le_bytes());
    f.extend_from_slice(&0u32.to_le_bytes());
    let pixels_at = f.len() as u32;
    f.extend((0..w * h * samples).map(|i| (i * 7 % 251) as u8));
    let resources_at = f.len() as u32;
    f.extend_from_slice(resources);
    if f.len() % 2 == 1 {
        f.push(0);
    }
    let mut entries: Vec<(u16, u16, u32, u32)> = vec![
        (256, 4, 1, w),
        (257, 4, 1, h),
        (258, 3, samples, if extra { 0x0008_0008 } else { 8 }),
        (259, 3, 1, 1),
        (262, 3, 1, 1),
        (273, 4, 1, pixels_at),
        (274, 3, 1, u32::from(orientation)),
        (277, 3, 1, samples),
        (278, 4, 1, h),
        (279, 4, 1, w * h * samples),
    ];
    if extra {
        entries.push((338, 3, 1, 0));
    }
    entries.push((34377, 7, resources.len() as u32, resources_at));
    let ifd_at = f.len() as u32;
    f[4..8].copy_from_slice(&ifd_at.to_le_bytes());
    f.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, ty, count, value) in entries {
        f.extend_from_slice(&tag.to_le_bytes());
        f.extend_from_slice(&ty.to_le_bytes());
        f.extend_from_slice(&count.to_le_bytes());
        f.extend_from_slice(&value.to_le_bytes());
    }
    f.extend_from_slice(&0u32.to_le_bytes());
    f
}

#[test]
fn tiff_turned_by_its_orientation_skips_paths_with_a_warning() {
    let doc = doc_with_all_paths();
    let raw = resources_to_bytes(&crate::psd_export::path_resources(&doc, &mut Vec::new())).unwrap();
    for extra in [false, true] {
        // As stored (orientation 1) the paths open; turned (6) they are left out, and a warning says so.
        let upright = import_flat_result("o1.tif", &gray_tiff(64, 48, 1, &raw, extra));
        assert_eq!(upright.document.size, Size::new(64, 48), "extra {extra}");
        assert_all_paths_match(&upright.document, &doc);
        // The extra sample only becomes a channel on the whole-image route.
        assert_eq!(upright.document.channels.len(), usize::from(extra), "extra {extra}");
        assert!(!upright.warnings.iter().any(|w| w.contains("turned upright")), "extra {extra}: {:?}", upright.warnings);

        for orientation in [2u16, 6, 8] {
            let turned = import_flat_result("o.tif", &gray_tiff(64, 48, orientation, &raw, extra));
            let want = if orientation >= 5 { Size::new(48, 64) } else { Size::new(64, 48) };
            assert_eq!(turned.document.size, want, "orientation {orientation} extra {extra}");
            assert!(turned.document.paths.is_empty(), "orientation {orientation} extra {extra}");
            assert!(turned.document.work_path.is_none(), "orientation {orientation} extra {extra}");
            assert!(turned.document.clipping_path.is_none(), "orientation {orientation} extra {extra}");
            assert!(turned.warnings.iter().any(|w| w.contains("turned upright")), "orientation {orientation} extra {extra}: {:?}", turned.warnings);
        }
    }
}

#[test]
fn psd_undecodable_clipping_path_resource_survives_resave() {
    let payload = vec![20, b'a', b'b'];
    let mut file = crate::document_to_psd(&painted_doc(32, 24)).unwrap();
    file.resources.push(ImageResource::new(vector_map::CLIPPING_PATH, payload.clone()));
    let bytes = file.to_bytes().unwrap();

    let opened = crate::import("damaged_clip.psd", &bytes).unwrap().document;
    let resaved = crate::export(&opened, "resaved.psd", &ExportOptions::default()).unwrap();
    let parsed = craft_psd::PsdFile::from_bytes(&resaved.bytes).unwrap();
    let preserved = parsed.resources.iter().find(|r| r.id == vector_map::CLIPPING_PATH).expect("undecodable 2999 preserved on PSD re-save");
    assert_eq!(preserved.data, payload);
}
