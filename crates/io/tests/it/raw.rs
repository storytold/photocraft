//! Camera raw import: synthetic DNG / CR2 develop into a 16-bit ProPhoto
//! document; unsupported raw variants fall back to the embedded preview.

use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
use photocraft_color::{ColorMode, SampleType};
use photocraft_io::{IoError, import};
use photocraft_raw::testgen::{Cr2Spec, DngSpec, TiffBuilder, Val, mosaic, scene};

#[test]
fn dng_opens_as_16_bit_prophoto() {
    let (w, h) = (40, 24);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    spec.as_shot_neutral = Some([0.6, 1.0, 0.8]);
    let r = import("shot.dng", &spec.build()).unwrap();
    let d = &r.document;
    assert_eq!((d.size.width, d.size.height), (40, 24));
    assert_eq!(d.mode, ColorMode::Rgb);
    assert_eq!(d.depth, SampleType::U16);
    assert_eq!(d.layers.len(), 1);
    let icc = d.icc_profile.as_ref().expect("profile");
    assert_eq!(icc.as_slice(), &craft_cms::Builtin::ProPhotoCompat.profile().to_bytes()[..]);
    assert!(r.warnings.iter().any(|w| w.contains("DNG") && w.contains("ProPhoto")), "{:?}", r.warnings);
}

/// #8125: a lossy DNG's floating-point LinearRaw data, JPEG XL-compressed, is developed (not
/// replaced by a preview). The test codestream is an integer one the reader takes as floats.
#[test]
fn floating_point_jpeg_xl_dng_is_developed() {
    use photocraft_raw::testgen::DngStorage;
    use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
    let (w, h) = (24, 16);
    let data: Vec<u16> = scene(w, h).iter().flat_map(|p| p.map(|v| (v * 20000.0) as u16)).collect();
    let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_ne_bytes()).collect();
    let mut segment = Vec::new();
    zune_jpegxl::JxlSimpleEncoder::new(&bytes, EncoderOptions::new(w, h, ColorSpace::RGB, BitDepth::Sixteen)).encode(&mut segment).unwrap();
    let mut spec = DngSpec::cfa(w, h, data);
    spec.samples = 3;
    spec.white = 0;
    spec.storage = DngStorage::JxlStrips { rows: h };
    spec.jxl_segments = vec![segment];
    spec.raw_extra = vec![(339, Val::Short(vec![3; 3]))];
    let r = import("lossy.dng", &spec.build()).unwrap();
    assert_eq!((r.document.size.width, r.document.size.height, r.document.depth), (24, 16, SampleType::U16));
    assert!(r.warnings.iter().all(|w| !w.contains("preview")), "{:?}", r.warnings);
}

/// #3497: a monochrome (one-sample LinearRaw) DNG, as VueScan writes film scans, opens as a
/// 16-bit RGB document (neutral grey) instead of failing as unsupported.
#[test]
fn monochrome_dng_opens() {
    let (w, h) = (40, 24);
    let data: Vec<u16> = (0..w * h).map(|i| (i % w * 1600) as u16).collect();
    let r = import("S261009_90_67.dng", &DngSpec::monochrome(w, h, data).build()).unwrap();
    let d = &r.document;
    assert_eq!((d.size.width, d.size.height, d.mode, d.depth), (40, 24, ColorMode::Rgb, SampleType::U16));
    assert!(r.warnings.iter().all(|w| !w.contains("colour matrix") && !w.contains("preview")), "{:?}", r.warnings);
}

#[test]
fn cr2_opens() {
    let (w, h) = (48, 16);
    let data = mosaic(&scene(w, h), w, [0, 1, 1, 2], 256, 12000);
    let spec =
        Cr2Spec { width: w, height: h, data, precision: 14, components: 2, slices: vec![24, 24], borders: None, wb_rggb: None, orientation: 6, model_id: None };
    let r = import("IMG_0001.CR2", &spec.build()).unwrap();
    // Orientation 6 rotates the 48×16 sensor image to 16×48.
    assert_eq!((r.document.size.width, r.document.size.height), (16, 48));
    assert_eq!(r.document.depth, SampleType::U16);
}

/// #6957: a developed raw keeps the raw's EXIF (camera, exposure), so File Info shows its Camera
/// Data. The raw's Orientation is left out: the developed image is already upright.
#[test]
fn a_developed_raw_keeps_its_exif() {
    let (w, h) = (48, 16);
    let data = mosaic(&scene(w, h), w, [0, 1, 1, 2], 256, 12000);
    let spec =
        Cr2Spec { width: w, height: h, data, precision: 14, components: 2, slices: vec![24, 24], borders: None, wb_rggb: None, orientation: 6, model_id: None };
    let r = import("IMG_0001.CR2", &spec.build()).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)), "developed, not a preview: {:?}", r.warnings);
    let exif = r.document.metadata.exif.as_deref().expect("the raw's EXIF");
    let camera = photocraft_algo::exif::read(exif);
    assert_eq!(camera.make.as_deref(), Some("Canon"));
    assert_eq!(camera.model.as_deref(), Some("Canon EOS Synthetic"));
    assert_eq!(camera.exposure_time, Some(0.01));
    assert_eq!(photocraft_codecs::exif_orientation(exif), 1, "no orientation to apply a second time");
    assert_eq!((r.document.size.width, r.document.size.height), (16, 48));
}

/// The tags of IFD0 of an EXIF block (a little-endian TIFF stream).
fn ifd0_tags(b: &[u8]) -> Vec<u16> {
    assert_eq!(&b[..2], b"II");
    let at = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    (0..usize::from(u16::from_le_bytes([b[at], b[at + 1]]))).map(|k| u16::from_le_bytes([b[at + 2 + 12 * k], b[at + 3 + 12 * k]])).collect()
}

/// The tags of the Exif directory of an EXIF block (a little-endian TIFF stream).
fn exif_ifd_tags(b: &[u8]) -> Vec<u16> {
    assert_eq!(&b[..2], b"II");
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
    let entries = |at: usize| (0..usize::from(u16_at(at))).map(move |k| at + 2 + 12 * k);
    let ifd0 = u32_at(4);
    let exif = entries(ifd0).find(|&e| u16_at(e) == 34665).map(|e| u32_at(e + 8)).expect("an Exif directory");
    entries(exif).map(u16_at).collect()
}

/// A Panasonic RW2 (its TIFF header has 0x55 for 42) with an Exif directory: the developed
/// document keeps it, without the Exif pixel dimensions (the sensor's, not the image's).
#[test]
fn a_developed_rw2_keeps_its_exif() {
    let (w, h, bits) = (20usize, 12usize, 12u32);
    let data: Vec<u16> = (0..w * h).map(|i| (i * 13 % 4000) as u16 + 200).collect();
    let mut t = TiffBuilder::default();
    let raw = t.blob(photocraft_raw::testgen::rw2_pack(&data, w, bits));
    let exif = t.ifd(vec![(33434, Val::Rational(vec![(1, 60)])), (40962, Val::Long(vec![w as u32])), (40963, Val::Long(vec![h as u32]))]);
    let white = ((1u32 << bits) - 1) as u16;
    let ifd0 = t.ifd(vec![
        (0x0002, Val::Short(vec![w as u16])),
        (0x0003, Val::Short(vec![h as u16])),
        (0x0004, Val::Short(vec![2])),
        (0x0005, Val::Short(vec![2])),
        (0x0006, Val::Short(vec![h as u16 - 2])),
        (0x0007, Val::Short(vec![w as u16 - 2])),
        (0x0009, Val::Short(vec![1])),
        (0x000A, Val::Short(vec![bits as u16])),
        (0x000E, Val::Short(vec![white])),
        (0x000F, Val::Short(vec![white])),
        (0x0010, Val::Short(vec![white])),
        (0x002D, Val::Short(vec![5])),
        (0x010F, Val::Ascii("Panasonic".into())),
        (0x0110, Val::Ascii("DC-Synthetic".into())),
        (0x0112, Val::Short(vec![1])),
        (0x0118, Val::Blobs(vec![raw])),
        (34665, Val::Ifds(vec![exif])),
    ]);
    t.chain = vec![ifd0];
    let mut bytes = t.build();
    bytes[2..4].copy_from_slice(b"U\0");
    let r = import("P1000001.RW2", &bytes).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)), "developed, not a preview: {:?}", r.warnings);
    let exif = r.document.metadata.exif.as_deref().expect("the raw's EXIF");
    let camera = photocraft_algo::exif::read(exif);
    assert_eq!((camera.make.as_deref(), camera.model.as_deref()), (Some("Panasonic"), Some("DC-Synthetic")));
    assert!(camera.exposure_time.is_some_and(|t| (t - 1.0 / 60.0).abs() < 1e-9));
    let tags = exif_ifd_tags(exif);
    assert!(tags.contains(&33434), "{tags:?}");
    assert!(!tags.contains(&40962) && !tags.contains(&40963), "no Exif pixel dimensions: {tags:?}");
}

/// A raw whose Exif directory holds only the pixel dimensions, which a developed image drops:
/// IFD0's camera make and model are kept on their own rather than lost with the empty directory.
#[test]
fn a_developed_raw_keeps_its_camera_when_the_exif_directory_empties() {
    let (w, h, bits) = (20usize, 12usize, 12u32);
    let data: Vec<u16> = (0..w * h).map(|i| (i * 13 % 4000) as u16 + 200).collect();
    let mut t = TiffBuilder::default();
    let raw = t.blob(photocraft_raw::testgen::rw2_pack(&data, w, bits));
    let exif = t.ifd(vec![(40962, Val::Long(vec![w as u32])), (40963, Val::Long(vec![h as u32]))]);
    let white = ((1u32 << bits) - 1) as u16;
    let ifd0 = t.ifd(vec![
        (0x0002, Val::Short(vec![w as u16])),
        (0x0003, Val::Short(vec![h as u16])),
        (0x0004, Val::Short(vec![2])),
        (0x0005, Val::Short(vec![2])),
        (0x0006, Val::Short(vec![h as u16 - 2])),
        (0x0007, Val::Short(vec![w as u16 - 2])),
        (0x0009, Val::Short(vec![1])),
        (0x000A, Val::Short(vec![bits as u16])),
        (0x000E, Val::Short(vec![white])),
        (0x000F, Val::Short(vec![white])),
        (0x0010, Val::Short(vec![white])),
        (0x002D, Val::Short(vec![5])),
        (0x010F, Val::Ascii("Panasonic".into())),
        (0x0110, Val::Ascii("DC-Synthetic".into())),
        (0x0112, Val::Short(vec![1])),
        (0x0118, Val::Blobs(vec![raw])),
        (34665, Val::Ifds(vec![exif])),
    ]);
    t.chain = vec![ifd0];
    let mut bytes = t.build();
    bytes[2..4].copy_from_slice(b"U\0");
    let r = import("P1000001.RW2", &bytes).unwrap();
    let exif = r.document.metadata.exif.as_deref().expect("the raw's camera, without an Exif directory");
    let camera = photocraft_algo::exif::read(exif);
    assert_eq!((camera.make.as_deref(), camera.model.as_deref()), (Some("Panasonic"), Some("DC-Synthetic")));
    assert_eq!(camera.exposure_time, None);
}

/// A NEF-like file with Nikon's (undocumented) compression and a full-size
/// baseline JPEG preview in IFD0.
fn nef_with_preview() -> Vec<u8> {
    nef_with_preview_exif(false)
}

/// The same; `adobe_rgb`: the EXIF says the camera was set to Adobe RGB (ColorSpace
/// Uncalibrated, InteropIndex "R03"), as on a Sony body, and the JPEG carries no profile.
fn nef_with_preview_exif(adobe_rgb: bool) -> Vec<u8> {
    let img = Image::from_u8(32, 20, ChannelLayout::Rgb, vec![180; 32 * 20 * 3]).unwrap();
    let jpeg = photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let mut t = TiffBuilder::default();
    let strip = t.blob(vec![0; 64]);
    let preview = t.blob(jpeg.clone());
    let raw = t.ifd(vec![
        (256, Val::Long(vec![8])),
        (257, Val::Long(vec![8])),
        (258, Val::Short(vec![12])),
        (259, Val::Short(vec![34713])),
        (262, Val::Short(vec![32803])),
        (273, Val::Blobs(vec![strip])),
        (279, Val::Long(vec![64])),
        (33421, Val::Short(vec![2, 2])),
        (33422, Val::Byte(vec![0, 1, 1, 2])),
    ]);
    let mut tags = vec![
        (271, Val::Ascii("NIKON CORPORATION".into())),
        (330, Val::Ifds(vec![raw])),
        (513, Val::Blobs(vec![preview])),
        (514, Val::Long(vec![jpeg.len() as u32])),
    ];
    if adobe_rgb {
        let interop = t.ifd(vec![(0x0001, Val::Ascii("R03".into()))]);
        let exif = t.ifd(vec![(0xA001, Val::Short(vec![0xFFFF])), (0xA005, Val::Ifds(vec![interop]))]);
        tags.push((34665, Val::Ifds(vec![exif])));
    }
    let ifd0 = t.ifd(tags);
    t.chain = vec![ifd0];
    t.build()
}

#[test]
fn a_preview_fallback_keeps_the_colour_space_the_raw_states() {
    let tagged = import("DSC_0001.NEF", &nef_with_preview_exif(true)).unwrap();
    let icc = tagged.document.icc_profile.as_deref().expect("an Adobe RGB preview opens tagged");
    let profile = craft_cms::Profile::parse(icc).unwrap();
    assert!(profile.same_colors(craft_cms::Builtin::AdobeRgbCompat.profile()));
    // Unstated: untagged sRGB, as before.
    assert!(import("DSC_0001.NEF", &nef_with_preview()).unwrap().document.icc_profile.is_none());
}

#[test]
fn unsupported_raw_falls_back_to_the_embedded_preview() {
    let r = import("DSC_0001.NEF", &nef_with_preview()).unwrap();
    assert_eq!((r.document.size.width, r.document.size.height), (32, 20));
    assert!(r.warnings.first().is_some_and(|w| w.contains("Nikon compressed NEF") && w.contains("embedded")), "{:?}", r.warnings);
}

/// A DNG 1.7 laid out as converters write one with JPEG XL raw data: an 8×6 JPEG thumbnail in
/// IFD0, raw data this reader refuses (here 64-bit floating-point LinearRaw), and a 40×30 preview
/// compressed with JPEG XL, stored as the raw is (IFD0 Orientation 6).
fn dng_with_jxl_preview() -> Vec<u8> {
    use zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
    let thumb = Image::from_u8(8, 6, ChannelLayout::Rgb, vec![90; 8 * 6 * 3]).unwrap();
    let thumb = photocraft_codecs::encode(&thumb, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let (w, h) = (40usize, 30usize);
    let rgb: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 6) as u8, (i / w * 8) as u8, 120]).collect();
    let mut preview = Vec::new();
    zune_jpegxl::JxlSimpleEncoder::new(&rgb, EncoderOptions::new(w, h, ColorSpace::RGB, BitDepth::Eight)).encode(&mut preview).unwrap();
    let mut t = TiffBuilder::default();
    let raw_strip = t.blob(vec![0; 4 * 4 * 3 * 8]);
    let raw = t.ifd(vec![
        (254, Val::Long(vec![0])),
        (256, Val::Long(vec![4])),
        (257, Val::Long(vec![4])),
        (258, Val::Short(vec![64, 64, 64])),
        (259, Val::Short(vec![1])),
        (262, Val::Short(vec![34892])),
        (273, Val::Blobs(vec![raw_strip])),
        (277, Val::Short(vec![3])),
        (278, Val::Long(vec![4])),
        (279, Val::Long(vec![4 * 4 * 3 * 8])),
        (339, Val::Short(vec![3, 3, 3])),
    ]);
    let preview_len = preview.len() as u32;
    let preview_strip = t.blob(preview);
    let preview = t.ifd(vec![
        (254, Val::Long(vec![1])),
        (256, Val::Long(vec![w as u32])),
        (257, Val::Long(vec![h as u32])),
        (258, Val::Short(vec![8, 8, 8])),
        (259, Val::Short(vec![52546])),
        (262, Val::Short(vec![2])),
        (273, Val::Blobs(vec![preview_strip])),
        (277, Val::Short(vec![3])),
        (278, Val::Long(vec![h as u32])),
        (279, Val::Long(vec![preview_len])),
        (50970, Val::Long(vec![2])),
    ]);
    let thumb_len = thumb.len() as u32;
    let thumb_strip = t.blob(thumb);
    let ifd0 = t.ifd(vec![
        (254, Val::Long(vec![1])),
        (256, Val::Long(vec![8])),
        (257, Val::Long(vec![6])),
        (258, Val::Short(vec![8, 8, 8])),
        (259, Val::Short(vec![7])),
        (262, Val::Short(vec![6])),
        (271, Val::Ascii("Synthetic".into())),
        (273, Val::Blobs(vec![thumb_strip])),
        (274, Val::Short(vec![6])),
        (277, Val::Short(vec![3])),
        (278, Val::Long(vec![6])),
        (279, Val::Long(vec![thumb_len])),
        (330, Val::Ifds(vec![raw, preview])),
        (50706, Val::Byte(vec![1, 7, 0, 0])),
    ]);
    t.chain = vec![ifd0];
    t.build()
}

/// #8125: a DNG whose raw data isn't supported opens its full JPEG XL preview, upright, not
/// the small JPEG thumbnail.
#[test]
fn unsupported_dng_falls_back_to_its_jpeg_xl_preview() {
    let r = import("photo.dng", &dng_with_jxl_preview()).unwrap();
    assert_eq!((r.document.size.width, r.document.size.height), (30, 40), "the 40×30 preview, turned upright: {:?}", r.warnings);
    let w = r.warnings.first().map_or("", String::as_str);
    assert!(w.contains("floating-point") && w.contains("40x30 JPEG XL preview"), "{:?}", r.warnings);
}

#[test]
fn unsupported_raw_without_preview_is_a_clear_error() {
    let mut cr3 = vec![0, 0, 0, 24];
    cr3.extend_from_slice(b"ftypcrx ");
    cr3.extend_from_slice(&[0; 12]);
    match import("IMG_0001.CR3", &cr3) {
        Err(e @ IoError::Raw(_)) => assert!(e.to_string().contains("CR3"), "{e}"),
        Err(e) => panic!("expected a raw error, got {e}"),
        Ok(_) => panic!("CR3 must not decode yet"),
    }
}

#[test]
fn cr3_opens_its_upright_camera_jpeg_with_explicit_preview_warning() {
    let img = Image::from_u8(32, 20, ChannelLayout::Rgb, vec![180; 32 * 20 * 3]).unwrap();
    let jpeg = photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let raw = photocraft_raw::testgen::cr3_preview(&jpeg, 6);
    let r = import("shot.cr3", &raw).unwrap();
    assert_eq!((r.document.size.width, r.document.size.height), (20, 32));
    assert_eq!(r.document.depth, SampleType::U8);
    assert!(r.warnings[0].contains("8-bit, not the raw sensor data"));
    assert!(r.warnings[0].contains("CR3"));
}

/// A little-endian TIFF stream whose first directory holds `entries`: a CR3 CMT box.
fn cmt(entries: Vec<(u16, Val)>) -> Vec<u8> {
    let mut t = TiffBuilder::default();
    let ifd = t.ifd(entries);
    t.chain = vec![ifd];
    t.build()
}

/// A plain 32x20 camera JPEG.
fn camera_jpeg() -> Vec<u8> {
    let img = Image::from_u8(32, 20, ChannelLayout::Rgb, vec![180; 32 * 20 * 3]).unwrap();
    photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap()
}

/// A CR3 keeps its camera data in CMT boxes (IFD0 in CMT1, the Exif directory in CMT2, GPS in
/// CMT4), not in a TIFF stream: the preview it opens keeps it for File Info's Camera Data,
/// upright (the preview is already turned) and with the Exif pixel dimensions of the image.
#[test]
fn a_cr3_preview_keeps_the_raws_camera_data() {
    let ifd0 = [(271, Val::Ascii("Canon".into())), (272, Val::Ascii("Canon EOS Synthetic".into()))];
    let exif = [
        (33434, Val::Rational(vec![(1, 200)])),
        (33437, Val::Rational(vec![(56, 10)])),
        (34855, Val::Short(vec![800])),
        (42036, Val::Ascii("RF24-105mm F4 L IS USM".into())),
        (40962, Val::Long(vec![6720])),
        (40963, Val::Long(vec![4480])),
    ];
    let raw = photocraft_raw::testgen::cr3_preview_with_exif(&camera_jpeg(), 6, &ifd0, &exif, &[(0, Val::Byte(vec![2, 3, 0, 0]))]);
    let r = import("shot.cr3", &raw).unwrap();
    assert!(r.warnings[0].contains("CR3"), "the preview: {:?}", r.warnings);
    assert_eq!((r.document.size.width, r.document.size.height), (20, 32), "upright");
    let exif = r.document.metadata.exif.as_deref().expect("the CR3's EXIF");
    let camera = photocraft_algo::exif::read(exif);
    assert_eq!((camera.make.as_deref(), camera.model.as_deref()), (Some("Canon"), Some("Canon EOS Synthetic")));
    assert_eq!(camera.lens.as_deref(), Some("RF24-105mm F4 L IS USM"));
    assert_eq!((camera.exposure_time, camera.f_number, camera.iso), (Some(1.0 / 200.0), Some(5.6), Some(800.0)));
    assert_eq!(photocraft_codecs::exif_orientation(exif), 1, "no orientation to apply a second time");
    let stated = craft_metadata::read_exif(exif);
    assert_eq!((stated.width, stated.height), (Some(20), Some(32)), "the image's size, not the sensor's");
    assert!(ifd0_tags(exif).contains(&34853), "the GPS directory");
}

/// A CMT2 in the other byte order than CMT1 is still read: its values are not read the wrong
/// way round, nor dropped.
#[test]
fn a_cr3_exif_directory_in_the_other_byte_order_is_read() {
    let mut t = TiffBuilder { big_endian: true, ..Default::default() };
    let ifd = t.ifd(vec![(33434, Val::Rational(vec![(1, 200)]))]);
    t.chain = vec![ifd];
    let boxes = [(*b"CMT1", cmt(vec![(271, Val::Ascii("Canon".into()))])), (*b"CMT2", t.build())];
    let r = import("shot.cr3", &photocraft_raw::testgen::cr3_with_boxes(&camera_jpeg(), &boxes)).unwrap();
    let camera = photocraft_algo::exif::read(r.document.metadata.exif.as_deref().expect("EXIF"));
    assert_eq!((camera.make.as_deref(), camera.exposure_time), (Some("Canon"), Some(1.0 / 200.0)));
}

/// A CR3 preview that carries an EXIF block of its own (here only an orientation) still gets the
/// raw's camera data.
#[test]
fn a_cr3_preview_with_its_own_exif_takes_the_raws_camera_data() {
    let plain = camera_jpeg();
    let app1 = [b"Exif\0\0".as_slice(), &cmt(vec![(274, Val::Short(vec![1]))])].concat();
    let jpeg = [&plain[..2], &[0xFF, 0xE1], &((app1.len() + 2) as u16).to_be_bytes(), &app1, &plain[2..]].concat();
    let ifd0 = [(271, Val::Ascii("Canon".into())), (272, Val::Ascii("Canon EOS Synthetic".into()))];
    let r = import("shot.cr3", &photocraft_raw::testgen::cr3_preview_with_exif(&jpeg, 1, &ifd0, &[], &[])).unwrap();
    let camera = photocraft_algo::exif::read(r.document.metadata.exif.as_deref().expect("EXIF"));
    assert_eq!((camera.make.as_deref(), camera.model.as_deref()), (Some("Canon"), Some("Canon EOS Synthetic")));
}

/// A damaged CMT2 before a good one: the good one's exposure is read.
#[test]
fn a_damaged_cmt2_gives_way_to_a_later_one() {
    let boxes = [
        (*b"CMT1", cmt(vec![(271, Val::Ascii("Canon".into()))])),
        (*b"CMT2", b"II*\0\xff\xff\0\0".to_vec()),
        (*b"CMT2", cmt(vec![(33434, Val::Rational(vec![(1, 200)]))])),
    ];
    let r = import("shot.cr3", &photocraft_raw::testgen::cr3_with_boxes(&camera_jpeg(), &boxes)).unwrap();
    let camera = photocraft_algo::exif::read(r.document.metadata.exif.as_deref().expect("EXIF"));
    assert_eq!((camera.make.as_deref(), camera.exposure_time), (Some("Canon"), Some(1.0 / 200.0)));
}

/// A RAF's EXIF is in the camera's JPEG: the developed document keeps its camera data, without
/// the JPEG's orientation (the developed image is already upright).
#[test]
fn a_developed_raf_keeps_the_camera_data_of_its_jpeg() {
    use photocraft_raw::testgen::{RafSpec, mosaic_cfa};
    let (w, h) = (24, 12);
    let raf = RafSpec { orientation: 6, ..RafSpec::new(w, h, mosaic_cfa(&scene(w, h), w, &[0, 1, 1, 2], 2, 1024, 16000), vec![0, 1, 1, 2]) };
    let r = import("DSCF0001.RAF", &raf.build()).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)), "developed, not a preview: {:?}", r.warnings);
    let exif = r.document.metadata.exif.as_deref().expect("the RAF's EXIF");
    let camera = photocraft_algo::exif::read(exif);
    assert_eq!((camera.make.as_deref(), camera.model.as_deref()), (Some("FUJIFILM"), Some("X-Synthetic")));
    assert_eq!(photocraft_codecs::exif_orientation(exif), 1, "no orientation to apply a second time");
}

/// Cut short anywhere, a CR3 with camera data opens or fails, never panics.
#[test]
fn truncated_cr3s_with_camera_data_do_not_panic() {
    let ifd0 = [(271, Val::Ascii("Canon".into()))];
    let exif = [(33434, Val::Rational(vec![(1, 200)]))];
    let b = photocraft_raw::testgen::cr3_preview_with_exif(&camera_jpeg(), 6, &ifd0, &exif, &[(0, Val::Byte(vec![2, 3, 0, 0]))]);
    for n in 0..b.len() {
        let _ = import("shot.cr3", &b[..n]);
    }
}

#[test]
fn damaged_raw_opens_its_camera_jpeg_with_a_warning() {
    use photocraft_raw::testgen::{RafPacking, RafSpec, XTRANS};
    let img = Image::from_u8(32, 20, ChannelLayout::Rgb, vec![120; 32 * 20 * 3]).unwrap();
    let jpeg = photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    // A lossless compressed RAF (all-zero samples) with a real camera JPEG.
    let mut spec = RafSpec::new(780, 18, vec![0; 780 * 18], XTRANS.to_vec());
    spec.packing = RafPacking::Compressed { lossy: false };
    spec.black = vec![0];
    spec.preview_jpeg = Some(jpeg);
    let mut b = spec.build();
    assert_eq!(import("DSCF0001.RAF", &b).unwrap().document.depth, SampleType::U16, "intact: developed");

    // Zero bits inside the first stripe overrun the residual escape: malformed sensor data.
    let at = b.windows(5).position(|w| w == b"IS\x01\x10\x0e").unwrap();
    b[at + 96..at + 160].fill(0);
    let r = import("DSCF0001.RAF", &b).unwrap();
    assert_eq!((r.document.size.width, r.document.size.height, r.document.depth), (32, 20, SampleType::U8));
    assert!(r.warnings[0].contains("damaged") && r.warnings[0].contains("8-bit, not the raw sensor data"), "{:?}", r.warnings);

    // Without a usable preview it stays an error.
    spec.preview_jpeg = None;
    let mut b = spec.build();
    let at = b.windows(5).position(|w| w == b"IS\x01\x10\x0e").unwrap();
    b[at + 96..at + 160].fill(0);
    match import("DSCF0001.RAF", &b) {
        Err(e @ IoError::Raw(_)) => assert!(e.to_string().contains("malformed"), "{e}"),
        Err(e) => panic!("expected a raw error, got {e}"),
        Ok(_) => panic!("damaged sensor data without a preview must not open"),
    }
}

#[test]
fn truncated_raws_do_not_panic() {
    let b = nef_with_preview();
    for n in (0..b.len()).step_by(7) {
        let _ = import("x.nef", &b[..n]);
    }
}

/// Camera-space patches, each with a tonal ramp.
fn patches(w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut seed = 99u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    let colours: Vec<[f32; 3]> = (0..96).map(|_| [0.12 + 0.5 * rnd(), 0.12 + 0.5 * rnd(), 0.12 + 0.5 * rnd()]).collect();
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let ramp = 0.15 + 0.85 * ((x * 12) % w) as f32 / w as f32;
            colours[(y * 8 / h) * 12 + x * 12 / w].map(|v| v * ramp)
        })
        .collect()
}

/// A "camera JPEG" of `cam`: more saturated than sRGB primaries, with a brightening curve.
fn camera_rendering(cam: &[[f32; 3]], w: usize, h: usize) -> Vec<u8> {
    let k = [[1.3f32, -0.2, -0.1], [-0.15, 1.25, -0.1], [0.0, -0.25, 1.25]];
    let px: Vec<u8> = cam
        .iter()
        .flat_map(|c| {
            (0..3).map(move |i| {
                let v = (k[i][0] * c[0] + k[i][1] * c[1] + k[i][2] * c[2]).clamp(0.0, 1.0);
                let v = 1.6 * v / (1.0 + 0.6 * v);
                let e = if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                (e * 255.0).round() as u8
            })
        })
        .collect();
    jpeg(Image::from_u8(w as u32, h as u32, ChannelLayout::Rgb, px).unwrap())
}

#[test]
fn camera_matching_replaces_calibrated_color_and_survives_redevelopment() {
    use photocraft_io::raw::{CameraMatching, CameraModel, DEVELOPED_NOTE, RawTuning, developed_camera_matching, import_raw_tuned};

    let (w, h) = (480, 320);
    let camera = patches(w, h);
    let preview = camera_rendering(&camera, w, h);
    let mut raw = DngSpec::cfa(w, h, mosaic(&camera, w, [0, 1, 1, 2], 0, 65535));
    raw.make = "PhotoCraft Test".into();
    raw.model = "Studio".into();
    raw.as_shot_neutral = Some([1.0; 3]);
    raw.color_matrix1 = Some((21, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]));
    raw.ifd0_extra.push((514, Val::Long(vec![preview.len() as u32])));
    raw.ifd0_extra.push((513, Val::Long(vec![0])));
    let preview_offset = raw.build().len() as u32;
    raw.ifd0_extra.last_mut().unwrap().1 = Val::Long(vec![preview_offset]);
    let mut bytes = raw.build();
    bytes.extend(preview);

    let factory = import("studio.dng", &bytes).unwrap();
    let policy = CameraMatching { global: false, cameras: vec![(CameraModel { make: raw.make, model: raw.model }, true)] };
    let opts = photocraft_io::ImportOptions { camera_matching: Some(std::sync::Arc::new(policy)), ..Default::default() };
    let matched = photocraft_io::import_with_options("studio.dng", &bytes, &opts).unwrap();
    assert!(fitted(&matched.warnings), "{:?}", matched.warnings);
    let redeveloped = import_raw_tuned("studio.dng", &bytes, &RawTuning { camera_matching: true, ..Default::default() }).unwrap().0;
    let pixels = |r: &photocraft_io::ImportResult| photocraft_io::document_to_image(&r.document, &mut Vec::new()).unwrap().data().to_vec();
    assert_ne!(pixels(&factory), pixels(&matched), "camera rendering changes the sensor develop");
    assert_eq!(pixels(&matched), pixels(&redeveloped), "re-developing retains the camera rendering");
    assert!(!developed_camera_matching(&factory.warnings));
    assert!(developed_camera_matching(&matched.warnings), "initial open retains the requested look");
    assert!(developed_camera_matching(&redeveloped.warnings), "tuned open retains the requested look for further redevelops");
    assert!(!redeveloped.warnings.iter().any(|warning| warning.contains(DEVELOPED_NOTE)), "tuned open is not a default open");
}

fn jpeg(img: Image) -> Vec<u8> {
    photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions { jpeg_quality: 95, ..Default::default() }).unwrap()
}

/// An uncompressed NEF-like raw of `cam` with an optional JPEG preview in IFD0.
fn nef_uncompressed(cam: &[[f32; 3]], w: usize, h: usize, preview: Option<Vec<u8>>) -> Vec<u8> {
    nef_uncompressed_with_wb(cam, w, h, preview, None)
}

fn nef_uncompressed_with_wb(cam: &[[f32; 3]], w: usize, h: usize, preview: Option<Vec<u8>>, wb: Option<[u32; 2]>) -> Vec<u8> {
    let data = mosaic(cam, w, [0, 1, 1, 2], 0, 4095);
    let mut t = TiffBuilder::default();
    let strip = t.blob(data.iter().flat_map(|v| v.to_le_bytes()).collect());
    let raw = t.ifd(vec![
        (254, Val::Long(vec![0])),
        (256, Val::Long(vec![w as u32])),
        (257, Val::Long(vec![h as u32])),
        (258, Val::Short(vec![12])),
        (259, Val::Short(vec![1])),
        (262, Val::Short(vec![32803])),
        (273, Val::Blobs(vec![strip])),
        (277, Val::Short(vec![1])),
        (278, Val::Long(vec![h as u32])),
        (279, Val::Long(vec![(data.len() * 2) as u32])),
        (33421, Val::Short(vec![2, 2])),
        (33422, Val::Byte(vec![0, 1, 1, 2])),
    ]);
    let mut ifd0 = vec![(271, Val::Ascii("NIKON CORPORATION".into())), (330, Val::Ifds(vec![raw]))];
    if let Some([r, b]) = wb {
        let mut note = TiffBuilder::default();
        let note_ifd = note.ifd(vec![(0x000C, Val::Rational(vec![(r, 1024), (b, 1024), (1, 1), (1, 1)]))]);
        note.chain = vec![note_ifd];
        let mut maker = b"Nikon\0\x02\x10\0\0".to_vec();
        maker.extend(note.build());
        let exif = t.ifd(vec![(37500, Val::Undefined(maker))]);
        ifd0.push((34665, Val::Ifds(vec![exif])));
    }
    if let Some(j) = preview {
        let len = j.len() as u32;
        let b = t.blob(j);
        ifd0.extend([(513, Val::Blobs(vec![b])), (514, Val::Long(vec![len]))]);
    }
    let ifd0 = t.ifd(ifd0);
    t.chain = vec![ifd0];
    t.build()
}

fn fitted(warnings: &[String]) -> bool {
    warnings.iter().any(|w| w.contains("fitted to the camera's embedded JPEG"))
}

fn fallback(warnings: &[String]) -> bool {
    warnings.iter().any(|w| w.contains("sRGB primaries"))
}

#[test]
fn uncalibrated_raw_takes_its_colour_from_the_camera_jpeg() {
    let (w, h) = (480, 320);
    let cam = patches(w, h);
    let r = import("DSC_0002.NEF", &nef_uncompressed(&cam, w, h, Some(camera_rendering(&cam, w, h)))).unwrap();
    assert!(fitted(&r.warnings) && !fallback(&r.warnings), "{:?}", r.warnings);
    assert_eq!((r.document.size.width, r.document.size.height), (480, 320));
    assert_eq!(r.document.depth, SampleType::U16);
}

/// #9985: a sidecar's crop is measured on the raw as stored, before its Orientation turns it
/// upright: the developed frame is cropped to the same sensor pixels, whichever way it is turned.
#[test]
fn camera_raw_tuning_crops_in_the_stored_orientation() {
    use photocraft_io::camera_raw_xmp::Crop;
    use photocraft_io::raw::{RawTuning, import_raw_tuned};
    let (w, h) = (40, 24);
    // Stored pixels x 4..24, y 6..18; then the upright frame's size and the same pixels in it.
    let crop = Crop { top: 0.25, left: 0.1, bottom: 0.75, right: 0.6 };
    for (orientation, size, [x0, y0, x1, y1]) in
        [(1, (40, 24), [4, 6, 24, 18]), (3, (40, 24), [16, 6, 36, 18]), (6, (24, 40), [6, 4, 18, 24]), (8, (24, 40), [6, 16, 18, 36])]
    {
        let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
        spec.as_shot_neutral = Some([0.6, 1.0, 0.8]);
        spec.orientation = orientation;
        let bytes = spec.build();
        let (full, _) = import_raw_tuned("shot.dng", &bytes, &RawTuning::default()).unwrap();
        let (cut, _) = import_raw_tuned("shot.dng", &bytes, &RawTuning { crop: Some(crop), ..Default::default() }).unwrap();
        assert_eq!((full.document.size.width, full.document.size.height), size, "orientation {orientation}");
        assert_eq!((cut.document.size.width, cut.document.size.height), (x1 - x0, y1 - y0), "orientation {orientation}");
        assert!(cut.warnings.iter().any(|n| n.contains(&format!("cropped to {}×{}", x1 - x0, y1 - y0))), "{:?}", cut.warnings);
        let full = photocraft_io::document_to_image(&full.document, &mut Vec::new()).unwrap();
        let cut = photocraft_io::document_to_image(&cut.document, &mut Vec::new()).unwrap();
        // 16-bit RGB: 6 bytes a pixel.
        let row = |y: u32| &full.data()[((y * size.0 + x0) * 6) as usize..((y * size.0 + x1) * 6) as usize];
        let expected: Vec<u8> = (y0..y1).flat_map(|y| row(y).to_vec()).collect();
        assert_eq!(cut.data(), expected, "orientation {orientation}: the crop is the same pixels of the uncropped develop");
    }
}

#[test]
fn raw_geometry_straightening_interpolates_the_transformed_image() {
    use photocraft_io::raw::{RawGeometry, RawTuning, import_raw_tuned};
    let data = (0..18 * 18).map(|i| (2000 + i * 130) as u16).collect();
    let bytes = DngSpec::monochrome(18, 18, data).build();
    let image = |angle| {
        let geometry = RawGeometry { angle, ..Default::default() };
        let (r, _) = import_raw_tuned("shot.dng", &bytes, &RawTuning { geometry, ..Default::default() }).unwrap();
        photocraft_io::document_to_image(&r.document, &mut Vec::new()).unwrap()
    };
    let full = image(0.0);
    let rotated = image(45.0);
    assert_eq!(rotated.dimensions(), full.dimensions());
    let red = |img: &Image, x: usize, y: usize| {
        let i = (y * 18 + x) * 6;
        u16::from_ne_bytes([img.data()[i], img.data()[i + 1]])
    };
    // At 45 degrees, the top left sample falls halfway down the left column.
    let (a, b) = (red(&full, 0, 8), red(&full, 0, 9));
    let got = red(&rotated, 0, 0);
    assert!(a < got && got < b);
    assert!(got.abs_diff(a.midpoint(b)) <= 1);
}

#[test]
fn raw_geometry_transforms_the_upright_crop_without_changing_its_samples() {
    use photocraft_io::camera_raw_xmp::Crop;
    use photocraft_io::raw::{RawDecode, RawGeometry, RawTuning, import_raw_tuned_from, orientation};
    let (w, h) = (40, 24);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    spec.orientation = 6;
    let bytes = spec.build();
    let decode = RawDecode::new(&bytes).unwrap();
    assert_eq!((orientation(&bytes), decode.orientation()), (Some(6), 6));
    let image = |tuning: RawTuning| {
        let (r, _) = import_raw_tuned_from("shot.dng", &bytes, &tuning, &decode).unwrap();
        photocraft_io::document_to_image(&r.document, &mut Vec::new()).unwrap()
    };
    let full = image(RawTuning::default());
    // Stored x 4..24 and y 3..15 become upright x 9..21 and y 4..24.
    // One clockwise turn and a horizontal flip transpose that upright selection.
    let crop = Some(Crop { top: 0.125, left: 0.1, bottom: 0.625, right: 0.6 });
    let geometry = RawGeometry { turns: 1, flip_horizontal: true, ..Default::default() };
    let cut = image(RawTuning { geometry, crop, ..Default::default() });
    assert_eq!(full.dimensions(), (24, 40));
    assert_eq!(cut.dimensions(), (20, 12));
    for y in 0..12 {
        for x in 0..20 {
            let src = ((4 + x) * 24 + (9 + y)) * 6;
            let dst = (y * 20 + x) * 6;
            assert_eq!(&cut.data()[dst..dst + 6], &full.data()[src..src + 6]);
        }
    }
}

#[test]
fn camera_raw_tuning_keeps_the_default_look_and_applies_user_gains_after_fitting() {
    use photocraft_io::raw::{RawTuning, fit_preview_look, import_raw_tuned};
    use photocraft_raw::{DevelopOptions, WhiteBalance, decode, develop_sensor};

    let (w, h) = (480, 320);
    let cam: Vec<_> = patches(w, h).into_iter().map(|c| c.map(|v| v * 0.6)).collect();
    let balanced: Vec<_> = cam.iter().map(|c| [c[0] * 2.0, c[1], c[2] * 1.5]).collect();
    let bytes = nef_uncompressed_with_wb(&cam, w, h, Some(camera_rendering(&balanced, w, h)), Some([2048, 1536]));
    let normal = import("camera.nef", &bytes).unwrap();
    assert!(fitted(&normal.warnings));
    let sensor = decode(&bytes, &Default::default()).unwrap();
    let look = fit_preview_look(&bytes, &sensor, &DevelopOptions::default()).unwrap();
    for tuning in [
        RawTuning::default(),
        RawTuning { exposure: 0.5, ..Default::default() },
        RawTuning { exposure: -0.5, temperature: 20.0, tint: -15.0, ..Default::default() },
    ] {
        let (got, applied) = import_raw_tuned("camera.nef", &bytes, &tuning).unwrap();
        assert!(applied && fitted(&got.warnings) && !fallback(&got.warnings), "{:?}", got.warnings);
        assert_eq!(got.document.depth, SampleType::U16);
        assert_eq!((got.document.size.width, got.document.size.height), (w as u32, h as u32));
        let gains = photocraft_algo::camera_raw::white_balance_gains(tuning.temperature, tuning.tint).map(f64::from);
        let expected = develop_sensor(
            &sensor,
            &DevelopOptions {
                exposure: f64::from(tuning.exposure),
                white_balance: WhiteBalance::Multipliers([2.0 * gains[0], gains[1], 1.5 * gains[2]]),
                camera_look: Some(look.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let expected_bytes: Vec<_> = expected.rgb.iter().flat_map(|v| v.to_ne_bytes()).collect();
        let actual = photocraft_io::document_to_image(&got.document, &mut Vec::new()).unwrap();
        assert_eq!(actual.data(), expected_bytes, "tuning {tuning:?} must not refit away the user controls");
        if tuning == RawTuning::default() {
            let original = photocraft_io::document_to_image(&normal.document, &mut Vec::new()).unwrap();
            assert_eq!(actual.data(), original.data());
        }
    }
}

#[test]
fn unusable_previews_keep_the_neutral_fallback() {
    let (w, h) = (480, 320);
    let cam = patches(w, h);
    let mut seed = 5u32;
    let noise: Vec<u8> = (0..w * h * 3)
        .map(|_| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as u8
        })
        .collect();
    let mut garbage = jpeg(Image::from_u8(64, 48, ChannelLayout::Rgb, vec![90; 64 * 48 * 3]).unwrap());
    let sos = garbage.windows(2).rposition(|p| p == [0xFF, 0xDA]).unwrap();
    garbage.truncate(sos + 8);
    garbage.extend(std::iter::repeat_n(0xAB, 200));
    let previews = [
        None,
        Some(jpeg(Image::from_u8(w as u32, h as u32, ChannelLayout::Rgb, noise).unwrap())),
        Some(jpeg(Image::from_u8(240, 240, ChannelLayout::Rgb, vec![128; 240 * 240 * 3]).unwrap())),
        Some(jpeg(Image::from_u8(w as u32, h as u32, ChannelLayout::Gray, vec![128; w * h]).unwrap())),
        Some(garbage),
    ];
    for (i, p) in previews.into_iter().enumerate() {
        let bytes = nef_uncompressed(&cam, w, h, p);
        let r = import("DSC_0003.NEF", &bytes).unwrap();
        assert!(fallback(&r.warnings) && !fitted(&r.warnings), "preview {i}: {:?}", r.warnings);
        let (tuned, wb) =
            photocraft_io::raw::import_raw_tuned("DSC_0003.NEF", &bytes, &photocraft_io::raw::RawTuning { exposure: 0.5, ..Default::default() }).unwrap();
        assert!(!wb && fallback(&tuned.warnings) && !fitted(&tuned.warnings), "preview {i}: {:?}", tuned.warnings);
        assert_eq!(tuned.document.depth, SampleType::U16);
    }
}

#[test]
fn truncated_raws_with_a_fittable_preview_do_not_panic() {
    let (w, h) = (96, 64);
    let cam = patches(w, h);
    let b = nef_uncompressed(&cam, w, h, Some(camera_rendering(&cam, w, h)));
    for n in (0..b.len()).step_by(211) {
        let _ = import("x.nef", &b[..n]);
        let _ = photocraft_io::raw::import_raw_tuned("x.nef", &b[..n], &Default::default());
    }
}

/// The open-time Camera Raw re-develop keeps the colour rendering the default open used: a raw
/// without calibration gets the same look fitted to its JPEG, so neutral settings give the same
/// pixels, and the previews' tone curve is the look's.
#[test]
fn a_re_develop_keeps_the_fitted_look() {
    let (w, h) = (480, 320);
    let mut cam = patches(w, h);
    // A blown highlight, as a real exposure has: a NEF states no white level, so the decoder takes each colour's
    // saturation plateau. Without one it took the brightest patch of the lowest colour for white.
    for y in 0..16 {
        cam[y * w..y * w + 16].fill([1.0; 3]);
    }
    let nef = nef_uncompressed(&cam, w, h, Some(camera_rendering(&cam, w, h)));
    let opened = import("DSC_0003.NEF", &nef).unwrap();
    let (again, _) = photocraft_io::raw::import_raw_tuned("DSC_0003.NEF", &nef, &Default::default()).unwrap();
    assert!(fitted(&again.warnings), "{:?}", again.warnings);
    let pixels = |d: &photocraft_doc::Document| {
        let s = d.layers[0].surface().unwrap();
        let mut px = vec![[0.0f32; 4]; w * h];
        s.read_rgba_into(photocraft_geom::Rect::new(0, 0, w as i32, h as i32), &mut px);
        px
    };
    assert_eq!(pixels(&opened.document), pixels(&again.document));
    let curve = photocraft_io::raw::tone_curve(&nef);
    assert!(curve.len() > 2 && curve.windows(2).all(|k| k[1][0] > k[0][0] && k[1][1] >= k[0][1]), "{curve:?}");
    // The camera's brightening curve: mid-grey comes out lighter.
    let mid = curve.iter().find(|k| k[0] >= 0.18).unwrap();
    assert!(mid[1] > mid[0], "{mid:?}");
}

/// The open-time Camera Raw dialog decodes the file once, in the open: its preview curve and
/// Open's re-develop reuse that decode and fitted look, and the developed pixels are those of
/// decoding and fitting again (#9432).
#[test]
fn a_kept_decode_gives_the_same_pixels_and_decodes_once() {
    use photocraft_io::raw::{
        Demosaic, RawDecode, RawTuning, decodes_on_this_thread, import_raw_demosaic_keeping, import_raw_tuned, import_raw_tuned_from, take_kept_decode,
    };
    let pixels = |r: &photocraft_io::ImportResult| photocraft_io::document_to_image(&r.document, &mut Vec::new()).unwrap().data().to_vec();

    let (w, h) = (480, 320);
    let cam = patches(w, h);
    let nef = nef_uncompressed(&cam, w, h, Some(camera_rendering(&cam, w, h)));
    let (dw, dh) = (40, 24);
    let mut dng = DngSpec::cfa(dw, dh, mosaic(&scene(dw, dh), dw, [0, 1, 1, 2], 0, 65535));
    dng.as_shot_neutral = Some([0.6, 1.0, 0.8]);
    let dng = dng.build();
    let (cw, ch) = (48, 16);
    let cr2 = Cr2Spec {
        width: cw,
        height: ch,
        data: mosaic(&scene(cw, ch), cw, [0, 1, 1, 2], 256, 12000),
        precision: 14,
        components: 2,
        slices: vec![24, 24],
        borders: None,
        wb_rggb: None,
        orientation: 6,
        model_id: None,
    }
    .build();

    for (name, bytes) in [("a.nef", &nef), ("b.dng", &dng), ("c.cr2", &cr2)] {
        // The open, keeping its decode: one decode in all.
        let before = decodes_on_this_thread();
        let opened = import_raw_demosaic_keeping(name, bytes, Demosaic::default()).unwrap();
        assert_eq!(decodes_on_this_thread() - before, 1, "{name}: the open");
        let kept = take_kept_decode(bytes).expect("the open kept its decode");
        assert!(take_kept_decode(bytes).is_none(), "{name}: taking it removes it");
        let mut reference = pixels(&import(name, bytes).unwrap());
        assert_eq!(pixels(&opened), reference, "{name}: keeping changes nothing about the open");
        assert_eq!(kept.tone_curve(), photocraft_io::raw::tone_curve(bytes), "{name}: curve");

        for tuning in [
            RawTuning::default(),
            RawTuning { exposure: 0.5, temperature: 20.0, tint: -15.0, shadows: 30.0, clarity: 20.0, ..Default::default() },
            RawTuning { demosaic: Demosaic::Bilinear, highlights: -40.0, ..Default::default() },
        ] {
            let (old, old_wb) = import_raw_tuned(name, bytes, &tuning).unwrap();
            let before = decodes_on_this_thread();
            let (new, new_wb) = import_raw_tuned_from(name, bytes, &tuning, &kept).unwrap();
            assert_eq!(decodes_on_this_thread() - before, 0, "{name}: Open decodes nothing again");
            assert_eq!((old_wb, &old.warnings), (new_wb, &new.warnings), "{name}");
            reference = pixels(&old);
            assert_eq!(pixels(&new), reference, "{name}: {tuning:?}");
        }
        // A decode made from the same bytes later (a miss of the open's) is as good.
        let later = RawDecode::new(bytes).unwrap();
        let (a, _) = import_raw_tuned_from(name, bytes, &RawTuning::default(), &later).unwrap();
        assert_eq!(pixels(&a), pixels(&import_raw_tuned(name, bytes, &RawTuning::default()).unwrap().0));
    }

    // A decode of another file is not used for this one.
    let other = RawDecode::new(&dng).unwrap();
    let before = decodes_on_this_thread();
    let (got, _) = import_raw_tuned_from("a.nef", &nef, &RawTuning::default(), &other).unwrap();
    assert_eq!(decodes_on_this_thread() - before, 1);
    assert_eq!(pixels(&got), pixels(&import_raw_tuned("a.nef", &nef, &RawTuning::default()).unwrap().0));
    assert_eq!((got.document.size.width, got.document.size.height), (w as u32, h as u32));
}

const DNG_KEYWORD_XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:subject><rdf:Bag><rdf:li>citrus blossom</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#;
const DNG_KEYWORD_IIM: &[u8; 12] = b"\x1c\x02\x19\x00\x07orchard";

fn save_dng_with_keywords(big_endian: bool, tuned: bool, tag: u16, value: Val) -> photocraft_doc::Metadata {
    let (w, h) = (40, 24);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    spec.big_endian = big_endian;
    spec.ifd0_extra.push((tag, value));
    use craft_tiff::tags;
    let input = spec.build_with_gps_ifd(vec![
        (tags::GPS_VERSION_ID, Val::Byte(vec![2, 3, 0, 0])),
        (tags::GPS_LATITUDE_REF, Val::Ascii("N".into())),
        (tags::GPS_LATITUDE, Val::Rational(vec![(12, 1), (30, 1), (0, 1)])),
        (tags::GPS_LONGITUDE_REF, Val::Ascii("W".into())),
        (tags::GPS_LONGITUDE, Val::Rational(vec![(34, 1), (15, 1), (0, 1)])),
    ]);
    let raw = if tuned {
        let tuning = photocraft_io::raw::RawTuning { exposure: 1.0, ..Default::default() };
        photocraft_io::raw::import_raw_tuned("keywords.dng", &input, &tuning).unwrap().0
    } else {
        import("keywords.dng", &input).unwrap()
    };
    let encoded = photocraft_io::export(&raw.document, "keywords.psd", &Default::default()).unwrap();
    let saved = import("keywords.psd", &encoded.bytes).unwrap().document.metadata;
    let exif = saved.exif.as_deref().expect("EXIF remains in the PSD");
    assert_eq!(photocraft_algo::exif::read(exif).make.as_deref(), Some("Photocraft"));
    let tiff = craft_tiff::Tiff::parse(exif).unwrap();
    let gps = tiff.ifds[0].gps.as_ref().expect("the GPS directory survives the PSD save");
    assert_eq!(gps.string(tags::GPS_LATITUDE_REF).as_deref(), Some("N"));
    assert_eq!(gps.f64s(tags::GPS_LATITUDE), Some(vec![12.0, 30.0, 0.0]));
    assert_eq!(gps.string(tags::GPS_LONGITUDE_REF).as_deref(), Some("W"));
    assert_eq!(gps.f64s(tags::GPS_LONGITUDE), Some(vec![34.0, 15.0, 0.0]));
    saved
}

#[test]
fn dng_xmp_keywords_survive_develop_and_psd_save() {
    for (big_endian, tuned) in [(false, false), (true, false), (false, true)] {
        let saved = save_dng_with_keywords(big_endian, tuned, craft_tiff::tags::XMP, Val::Byte(DNG_KEYWORD_XMP.as_bytes().to_vec()));
        assert!(saved.xmp.as_deref().is_some_and(|packet| packet.contains("<rdf:li>citrus blossom</rdf:li>")), "{:?}", saved.xmp);
    }
}

#[test]
fn dng_iptc_keywords_survive_develop_and_psd_save() {
    let words = DNG_KEYWORD_IIM.as_chunks::<4>().0;
    let little = words.iter().copied().map(u32::from_le_bytes).collect();
    let big = words.iter().copied().map(u32::from_be_bytes).collect();
    for (big_endian, field) in [(false, Val::Undefined(DNG_KEYWORD_IIM.to_vec())), (false, Val::Long(little)), (true, Val::Long(big))] {
        let saved = save_dng_with_keywords(big_endian, true, craft_tiff::tags::IPTC_NAA, field);
        let iim = saved.psd_resources.iter().find(|(id, _, _)| *id == 1028).map(|(_, _, bytes)| bytes.as_slice());
        assert_eq!(iim, Some(DNG_KEYWORD_IIM.as_slice()), "IPTC resource in the reopened PSD");
    }
}

#[test]
fn raw_open_legacy_baseline_pixels() {
    use photocraft_io::raw::{RawTuning, import_raw_tuned};

    fn fnv1a_u16(bytes: &[u8]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    }

    fn sample_rgb16(bytes: &[u8], w: usize, x: usize, y: usize) -> [u16; 3] {
        let off = (y * w + x) * 6;
        [
            u16::from_ne_bytes([bytes[off], bytes[off + 1]]),
            u16::from_ne_bytes([bytes[off + 2], bytes[off + 3]]),
            u16::from_ne_bytes([bytes[off + 4], bytes[off + 5]]),
        ]
    }

    let (w, h) = (16, 16);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 65535));
    spec.as_shot_neutral = Some([0.6, 1.0, 0.8]);
    let bytes = spec.build();

    let def = import("pin.dng", &bytes).unwrap();
    let def_img = photocraft_io::document_to_image(&def.document, &mut Vec::new()).unwrap();
    let def_px = [sample_rgb16(def_img.data(), w, 0, 0), sample_rgb16(def_img.data(), w, 7, 7), sample_rgb16(def_img.data(), w, 15, 15)];
    let def_hash = fnv1a_u16(def_img.data());

    let tuning = RawTuning {
        exposure: 0.75,
        temperature: 15.0,
        tint: -10.0,
        shadows: 25.0,
        highlights: -20.0,
        clarity: 15.0,
        texture: 10.0,
        dehaze: 5.0,
        ..Default::default()
    };
    let (tuned, wb) = import_raw_tuned("pin.dng", &bytes, &tuning).unwrap();
    let tuned_img = photocraft_io::document_to_image(&tuned.document, &mut Vec::new()).unwrap();
    let tuned_px = [sample_rgb16(tuned_img.data(), w, 0, 0), sample_rgb16(tuned_img.data(), w, 7, 7), sample_rgb16(tuned_img.data(), w, 15, 15)];
    let tuned_hash = fnv1a_u16(tuned_img.data());

    // Default RAW Open (`def_px`/`def_hash`) runs `craft_develop::sensor::demosaic` (`reflect` borders;
    // center pixel `[47838, 39368, 49721]` matches legacy bit-for-bit); `tuned_px`/`tuned_hash` reflects
    // the `craft_develop` cutover for `RawTuning` (`camera_raw::develop`). Whole-image hashes differ by
    // 1 LSB between MSVC and glibc `libm` float math on Windows.
    let expected_def_hash = if cfg!(target_os = "windows") { 15_396_184_765_895_906_317 } else { 10_802_259_885_448_765_778 };
    let expected_tuned_hash = if cfg!(target_os = "windows") { 2_792_208_992_597_872_838 } else { 12_255_299_099_314_572_538 };
    assert_eq!(
        (def_px, def_hash, wb, tuned_px, tuned_hash),
        (
            [[29689, 25226, 50514], [47838, 39368, 49721], [58598, 42281, 45071]],
            expected_def_hash,
            false,
            [[39333, 33449, 65535], [63354, 52144, 65535], [65535, 55781, 59230]],
            expected_tuned_hash,
        )
    );
}

#[test]
fn raw_open_camera_wb_legacy_baseline_pixels() {
    use photocraft_io::raw::{RawTuning, import_raw_tuned};

    fn fnv1a_u16(bytes: &[u8]) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    }

    fn sample_rgb16(bytes: &[u8], w: usize, x: usize, y: usize) -> [u16; 3] {
        let off = (y * w + x) * 6;
        [
            u16::from_ne_bytes([bytes[off], bytes[off + 1]]),
            u16::from_ne_bytes([bytes[off + 2], bytes[off + 3]]),
            u16::from_ne_bytes([bytes[off + 4], bytes[off + 5]]),
        ]
    }

    let (w, h) = (16, 16);
    let cam = scene(w, h);
    let no_wb_bytes = nef_uncompressed(&cam, w, h, None);
    let wb_bytes = nef_uncompressed_with_wb(&cam, w, h, None, Some([2048, 1536]));

    let no_wb_def = import("no_wb.nef", &no_wb_bytes).unwrap();
    let no_wb_img = photocraft_io::document_to_image(&no_wb_def.document, &mut Vec::new()).unwrap();

    let def = import("wb.nef", &wb_bytes).unwrap();
    let def_img = photocraft_io::document_to_image(&def.document, &mut Vec::new()).unwrap();
    assert_ne!(def_img.data(), no_wb_img.data(), "camera WB must change developed pixels");
    let def_px = [sample_rgb16(def_img.data(), w, 0, 0), sample_rgb16(def_img.data(), w, 7, 7), sample_rgb16(def_img.data(), w, 15, 15)];
    let def_hash = fnv1a_u16(def_img.data());

    let tuning = RawTuning {
        exposure: 0.75,
        temperature: 15.0,
        tint: -10.0,
        shadows: 25.0,
        highlights: -20.0,
        clarity: 15.0,
        texture: 10.0,
        dehaze: 5.0,
        ..Default::default()
    };
    let (tuned, wb) = import_raw_tuned("wb.nef", &wb_bytes, &tuning).unwrap();
    assert!(wb, "camera WB must be applied");
    let tuned_img = photocraft_io::document_to_image(&tuned.document, &mut Vec::new()).unwrap();
    let tuned_px = [sample_rgb16(tuned_img.data(), w, 0, 0), sample_rgb16(tuned_img.data(), w, 7, 7), sample_rgb16(tuned_img.data(), w, 15, 15)];
    let tuned_hash = fnv1a_u16(tuned_img.data());

    // Default RAW Open (`def_px`/`def_hash`) runs `craft_develop::sensor::demosaic` (`reflect` borders);
    // `tuned_px`/`tuned_hash` reflects the `craft_develop` cutover for `RawTuning` (`camera_raw::develop`).
    // The fixture states no white level, so the decoder infers it from the data: since storytold/craft-libs
    // 54db2f7117 a NEF's white is the lowest of the colours' saturation plateaus (was the plateau of all
    // samples), which developed this scene brighter. Windows and Linux agree on both hashes since then.
    assert_eq!(
        (def_px, def_hash, tuned_px, tuned_hash),
        (
            [[41938, 33561, 65535], [65535, 52420, 65535], [65535, 56754, 64373]],
            15_822_862_236_240_123_491,
            [[54884, 44037, 65535], [65535, 65535, 65535], [65535, 65535, 65535]],
            11_608_494_287_871_286_357,
        )
    );
}

#[test]
fn raf_camera_matching_uses_the_same_identity_as_the_developed_document() {
    use photocraft_io::raw::{CameraMatching, CameraModel, developed_camera_matching};
    use photocraft_raw::testgen::{RafSpec, mosaic_cfa};

    let (w, h) = (24, 12);
    let bytes = RafSpec::new(w, h, mosaic_cfa(&scene(w, h), w, &[0, 1, 1, 2], 2, 1024, 16000), vec![0, 1, 1, 2]).build();
    let factory = import("shot.raf", &bytes).unwrap();
    let model = CameraModel::from_exif(factory.document.metadata.exif.as_deref().unwrap()).unwrap();
    for global in [false, true] {
        let policy = CameraMatching { global, cameras: vec![(model.clone(), !global)] };
        let opts = photocraft_io::ImportOptions { camera_matching: Some(std::sync::Arc::new(policy)), ..Default::default() };
        let opened = photocraft_io::import_with_options("shot.raf", &bytes, &opts).unwrap();
        assert_eq!(developed_camera_matching(&opened.warnings), !global);
    }
}
