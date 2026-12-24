//! #24132: one layer row whose PackBits run overflows the row no longer empties the layer: its
//! rows are decoded again by the recovery decoder, that row clipped, and the import says so.
//! A row cut short still empties the layer, as before.

use craft_psd::compression::packbits;
use craft_psd::{ChannelData, Compression, PsdFile};
use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer};
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, export, import};

const W: usize = 8;
const H: usize = 6;

/// A document with one fully painted 8 × 6 layer over a white background, saved as PSD, with
/// the layer's red channel replaced by RLE rows from `row`.
fn psd_with_red_rows(row: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
    psd_with_rows_at(0, &[(0, &row)])
}

/// The encoded rows of a channel, by row.
type RowsOf<'a> = dyn Fn(usize) -> Vec<u8> + 'a;

/// [`psd_with_red_rows`] with the layer `top` rows down the document, and each listed channel
/// replaced by RLE rows from its function.
fn psd_with_rows_at(top: i32, channels: &[(i16, &RowsOf)]) -> Vec<u8> {
    let height = H as u32 + top.unsigned_abs();
    let mut d = Document::with_background("t", Size::new(W as u32, height), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let mut l = Layer::raster("art", PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(Rect::new(0, top, W as i32, top + H as i32), &[0.5, 0.25, 0.75, 1.0]);
    d.layers.push(l);
    let bytes = export(&d, "x.psd", &ExportOptions::default()).expect("export").bytes;
    let mut file = PsdFile::from_bytes(&bytes).expect("parse");
    let record = file.layers_mut().iter_mut().find(|r| r.name == b"art").expect("the layer");
    assert_eq!(record.rect.top, top, "the layer starts {top} rows down");
    for (id, row) in channels {
        let rows: Vec<Vec<u8>> = (0..H).map(row).collect();
        let mut data: Vec<u8> = rows.iter().flat_map(|r| u16::try_from(r.len()).unwrap().to_be_bytes()).collect();
        data.extend(rows.concat());
        let channel = record.channels.iter_mut().find(|c| c.id == *id).expect("the channel");
        *channel = ChannelData::new(*id, Some(Compression::Rle), data);
    }
    file.to_bytes().expect("serialize")
}

/// The layer's red samples, row by row (empty when the layer was emptied).
fn red_rows(doc: &Document) -> Vec<Vec<f32>> {
    red_rows_at(doc, 0)
}

/// [`red_rows`] of a layer `top` rows down the document.
fn red_rows_at(doc: &Document, top: i32) -> Vec<Vec<f32>> {
    let layer = doc.layers.iter().find(|l| l.name == "art").expect("the layer");
    let surface = layer.surface().expect("pixels");
    if surface.content_bounds().is_empty() {
        return Vec::new();
    }
    (top..top + H as i32).map(|y| (0..W as i32).map(|x| surface.pixel(x, y)[0]).collect()).collect()
}

#[test]
fn a_row_whose_run_overflows_it_is_clipped_and_the_layer_kept() {
    let value = 200u8;
    let good = |_: usize| packbits::encode_vec(&[value; W]);
    // Row 2: one run of 9 bytes (header -8) in a row of 8.
    let bytes = psd_with_red_rows(|r| if r == 2 { vec![(-8i8) as u8, value] } else { good(r) });
    let imp = import("x.psd", &bytes).expect("import");
    let rows = red_rows(&imp.document);
    assert_eq!(rows.len(), H, "the layer keeps its pixels: {:?}", imp.warnings);
    let expected = f32::from(value) / 255.0;
    for (y, row) in rows.iter().enumerate() {
        assert!(row.iter().all(|v| (v - expected).abs() < 1e-3), "row {y}: {row:?}");
    }
    assert!(imp.warnings.iter().any(|w| w.contains("\"art\"") && w.contains("channel 0 has 1 row") && w.contains("clipped")), "{:?}", imp.warnings);
}

#[test]
fn a_run_cut_short_still_empties_the_layer() {
    let value = 200u8;
    // Row 2: a literal packet that promises 8 bytes and holds 3.
    let bytes = psd_with_red_rows(|r| if r == 2 { vec![7, value, value, value] } else { packbits::encode_vec(&[value; W]) });
    let imp = import("x.psd", &bytes).expect("import");
    assert!(red_rows(&imp.document).is_empty(), "a truncated packet is not recovered");
    assert!(imp.warnings.iter().any(|w| w.contains("\"art\"") && w.contains("could not be decoded")), "{:?}", imp.warnings);
}

#[test]
fn a_row_whose_packets_end_short_still_empties_the_layer() {
    let value = 200u8;
    // Row 2: one complete literal of 1 byte in a row of 8.
    let bytes = psd_with_red_rows(|r| if r == 2 { vec![0, value] } else { packbits::encode_vec(&[value; W]) });
    let imp = import("x.psd", &bytes).expect("import");
    assert!(red_rows(&imp.document).is_empty(), "a short row is not padded into a layer");
    assert!(imp.warnings.iter().any(|w| w.contains("\"art\"") && w.contains("could not be decoded")), "{:?}", imp.warnings);
}

#[test]
fn a_row_with_no_data_still_empties_the_layer() {
    let value = 200u8;
    // Row 2 has a byte count of zero: its data is missing, not overflowing.
    let bytes = psd_with_red_rows(|r| if r == 2 { Vec::new() } else { packbits::encode_vec(&[value; W]) });
    let imp = import("x.psd", &bytes).expect("import");
    assert!(red_rows(&imp.document).is_empty(), "an empty row is not padded into a layer");
    assert!(imp.warnings.iter().any(|w| w.contains("\"art\"") && w.contains("could not be decoded")), "{:?}", imp.warnings);
}

#[test]
fn a_row_of_only_no_op_packets_still_empties_the_layer() {
    let value = 200u8;
    // Row 2 holds one PackBits no-op (128): data, but no samples.
    let bytes = psd_with_red_rows(|r| if r == 2 { vec![128] } else { packbits::encode_vec(&[value; W]) });
    let imp = import("x.psd", &bytes).expect("import");
    assert!(red_rows(&imp.document).is_empty(), "a row with no samples is not padded into a layer");
    assert!(imp.warnings.iter().any(|w| w.contains("\"art\"") && w.contains("could not be decoded")), "{:?}", imp.warnings);
}

/// eliets2 on #24170: a layer that starts below the top of the document, off a tile boundary,
/// keeps its rows: the recovered rows are counted from the layer's first row.
#[test]
fn a_layer_below_the_top_keeps_its_rows_when_one_is_clipped() {
    let value = 200u8;
    for top in [37, 300] {
        let bytes = psd_with_rows_at(top, &[(0, &|r: usize| if r == 2 { vec![(-8i8) as u8, value] } else { packbits::encode_vec(&[value; W]) })]);
        let imp = import("x.psd", &bytes).expect("import");
        let rows = red_rows_at(&imp.document, top);
        assert_eq!(rows.len(), H, "top {top}: the layer keeps its pixels: {:?}", imp.warnings);
        let expected = f32::from(value) / 255.0;
        for (y, row) in rows.iter().enumerate() {
            assert!(row.iter().all(|v| (v - expected).abs() < 1e-3), "top {top}, row {y}: {row:?}");
        }
    }
}

/// eliets2 on #24170: when a later channel can't be read and the layer is emptied, no warning
/// says the rest of the layer is as saved.
#[test]
fn a_layer_emptied_by_a_later_channel_says_nothing_was_clipped() {
    let value = 200u8;
    let red = |r: usize| if r == 2 { vec![(-8i8) as u8, value] } else { packbits::encode_vec(&[value; W]) };
    // Green, row 2: a literal packet that promises 8 bytes and holds 3.
    let green = |r: usize| if r == 2 { vec![7, value, value, value] } else { packbits::encode_vec(&[value; W]) };
    let bytes = psd_with_rows_at(0, &[(0, &red), (1, &green)]);
    let imp = import("x.psd", &bytes).expect("import");
    assert!(red_rows(&imp.document).is_empty(), "the layer is emptied");
    assert!(!imp.warnings.iter().any(|w| w.contains("clipped")), "{:?}", imp.warnings);
    assert!(imp.warnings.iter().any(|w| w.contains("channel 1") && w.contains("could not be decoded")), "{:?}", imp.warnings);
}
