//! #25917: Preferences › File Handling › Disable Compression of PSD and PSB Files writes every
//! layer, mask and merged-image channel raw (compression 0), and the file opens again with the
//! same pixels at 8, 16 and 32 bits.

use crate::common;
use craft_psd::{Compression, PsdFile};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, ColorTable, Document, Layer, LayerContent, LayerMask};
use photocraft_geom::Size;
use photocraft_io::{ExportOptions, export, import};

/// Two pattern layers, the top one with a mask, so layer, mask and merged channels are all written.
fn document(depth: SampleType) -> Document {
    let mut doc = Document::new("uncompressed", Size::new(61, 37), ColorMode::Rgb, depth);
    doc.layers.push(Layer::new("base", LayerContent::Raster(common::pattern(doc.pixel_format(), doc.bounds(), 3, false))));
    let mut top = Layer::new("top", LayerContent::Raster(common::pattern(doc.pixel_format(), doc.bounds(), 7, true)));
    top.mask =
        Some(LayerMask { surface: common::pattern(PixelFormat::new(ColorMode::Grayscale, depth, false), doc.bounds(), 5, false), ..LayerMask::reveal_all() });
    doc.layers.push(top);
    doc
}

fn save(doc: &Document, disable: bool) -> Vec<u8> {
    export(doc, "uncompressed.psd", &ExportOptions { psd_disable_compression: disable, ..Default::default() }).unwrap().bytes
}

#[test]
fn on_every_channel_is_written_raw_and_reopens_with_the_same_pixels() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let doc = document(depth);
        let bytes = save(&doc, true);
        let file = PsdFile::from_bytes(&bytes).unwrap();
        assert_eq!(file.image_data.compression, Compression::Raw, "{depth:?}: merged image");
        let mut channels = 0;
        for record in file.layers() {
            for ch in &record.channels {
                assert_eq!(ch.compression.unwrap_or(Compression::Raw), Compression::Raw, "{depth:?}: layer {:?} channel {}", record.name, ch.id);
                channels += 1;
            }
        }
        assert!(channels > 2 * 4, "{depth:?}: the layers' and the mask's channels were checked ({channels})");

        let compressed = import("uncompressed.psd", &save(&doc, false)).unwrap().document;
        let raw = import("uncompressed.psd", &bytes).unwrap().document;
        for (a, b) in compressed.layers.iter().zip(&raw.layers) {
            assert_eq!(a.surface().unwrap().read_region(doc.bounds()), b.surface().unwrap().read_region(doc.bounds()), "{depth:?}: {}", a.name);
        }
        assert!(bytes.len() > save(&doc, false).len(), "{depth:?}: the raw file is the bigger one");
    }
}

/// An opened PSD saved again unchanged writes back its stored merged image (#4089): with the
/// setting on, those same pixels are written raw.
#[test]
fn on_an_unchanged_reopened_file_keeps_its_merged_pixels_and_writes_them_raw() {
    for depth in [SampleType::U8, SampleType::U16] {
        let compressed = save(&document(depth), false);
        assert_ne!(PsdFile::from_bytes(&compressed).unwrap().image_data.compression, Compression::Raw, "{depth:?}: the source is compressed");
        let opened = import("uncompressed.psd", &compressed).unwrap().document;
        let file = PsdFile::from_bytes(&save(&opened, true)).unwrap();
        assert_eq!(file.image_data.compression, Compression::Raw, "{depth:?}: merged image");
        let source = PsdFile::from_bytes(&compressed).unwrap();
        assert_eq!(file.image_data.decode(&file.header).unwrap(), source.image_data.decode(&source.header).unwrap(), "{depth:?}: the stored merged pixels");
    }
}

/// A 32-bit file may store a compressed merged image that differs from its layers. With compression on, a save
/// renders the layers again (32-bit merged images are written raw only); with it off, the stored pixels are kept
/// and written raw.
#[test]
fn on_a_compressed_32_bit_merged_image_keeps_its_stored_pixels_and_writes_them_raw() {
    let mut file = PsdFile::from_bytes(&save(&document(SampleType::F32), false)).unwrap();
    let mut planes = file.decode_merged().unwrap();
    let plane = 61 * 37 * 4;
    let (red, blue) = (0.0_f32.to_be_bytes(), 1.0_f32.to_be_bytes());
    for (i, chunk) in planes[..plane].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *chunk = if i % 2 == 0 { red } else { blue };
    }
    for compression in [Compression::Zip, Compression::ZipPrediction] {
        let image = craft_psd::ImageData::encode(compression, &planes, &file.header).unwrap();
        file.image_data = image;
        let bytes = file.to_bytes().unwrap();
        let opened = import("stored.psd", &bytes).unwrap().document;
        let kept = PsdFile::from_bytes(&save(&opened, true)).unwrap();
        assert_eq!(kept.image_data.compression, Compression::Raw, "{compression:?}: merged image");
        assert_eq!(kept.image_data.decode(&kept.header).unwrap(), planes, "{compression:?}: the stored merged pixels");
        let rendered = PsdFile::from_bytes(&save(&opened, false)).unwrap();
        assert_ne!(rendered.image_data.decode(&rendered.header).unwrap(), planes, "{compression:?}: compression on renders the layers");
    }
}

/// With Maximize Compatibility off the merged image is the white placeholder; the issue did not measure it with the
/// setting on, so it keeps today's compression (a full-canvas white plane is tiny as RLE).
#[test]
fn the_white_placeholder_of_a_save_without_maximize_compatibility_keeps_its_compression() {
    for depth in [SampleType::U8, SampleType::U16] {
        let doc = document(depth);
        let merged = |maximize: bool, disable: bool| {
            let opts = ExportOptions { psd_maximize_compatibility: maximize, psd_disable_compression: disable, ..Default::default() };
            let file = PsdFile::from_bytes(&export(&doc, "uncompressed.psd", &opts).unwrap().bytes).unwrap();
            (
                file.image_data.compression,
                file.layers().iter().all(|r| r.channels.iter().all(|c| c.compression.unwrap_or(Compression::Raw) == Compression::Raw)),
            )
        };
        assert_eq!(merged(true, true), (Compression::Raw, true), "{depth:?}: a real merged image is raw");
        let (placeholder, layers_raw) = merged(false, true);
        assert_ne!(placeholder, Compression::Raw, "{depth:?}: the placeholder keeps its compression");
        assert!(layers_raw, "{depth:?}: the layers are still raw");
        assert_eq!(merged(false, false).0, placeholder, "{depth:?}: the same as with the setting off");
    }
}

/// The placeholder keeps its compression only while it is all the merged block holds: an alpha channel's real pixels
/// in the same block are written raw (CodeRabbit on #26302).
#[test]
fn a_placeholder_block_that_also_holds_an_alpha_channel_is_written_raw() {
    for depth in [SampleType::U8, SampleType::U16] {
        let mut doc = document(depth);
        let gray = PixelFormat::new(ColorMode::Grayscale, depth, false);
        doc.channels.push(AlphaChannel::new("Alpha 1", common::pattern(gray, doc.bounds(), 9, false)));
        let opts = ExportOptions { psd_maximize_compatibility: false, psd_disable_compression: true, ..Default::default() };
        let file = PsdFile::from_bytes(&export(&doc, "uncompressed.psd", &opts).unwrap().bytes).unwrap();
        assert_eq!(file.image_data.compression, Compression::Raw, "{depth:?}: the block holds real channel pixels");
    }
}

/// Multichannel, Indexed and Bitmap saves go through their own layerless writers: their merged image follows the
/// setting too (CodeRabbit on #26302), and RLE stays with the setting off.
#[test]
fn a_multichannel_indexed_or_bitmap_save_writes_its_merged_image_raw() {
    let flat = |mode: ColorMode| {
        let mut doc = Document::with_background("flat", Size::new(61, 37), ColorMode::Rgb, SampleType::U8, Color::rgba(1.0, 1.0, 1.0, 1.0));
        doc.mode = mode;
        if mode == ColorMode::Indexed {
            doc.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
        }
        doc
    };
    let mut multichannel = Document::new("inks", Size::new(61, 37), ColorMode::Multichannel, SampleType::U8);
    let gray = PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false);
    multichannel.channels.push(AlphaChannel::new("Cyan", common::pattern(gray, multichannel.bounds(), 9, false)));
    for doc in [multichannel, flat(ColorMode::Indexed), flat(ColorMode::Bitmap)] {
        let merged = |disable: bool| {
            let opts = ExportOptions { psd_disable_compression: disable, ..Default::default() };
            let file = PsdFile::from_bytes(&export(&doc, "layerless.psd", &opts).unwrap().bytes).unwrap();
            (file.header.color_mode, file.image_data.compression)
        };
        let (mode, on) = merged(true);
        assert_eq!(on, Compression::Raw, "{:?}: on", doc.mode);
        let (off_mode, off) = merged(false);
        assert_eq!((off_mode, off), (mode, Compression::Rle), "{:?}: off keeps RLE", doc.mode);
    }
}
