//! Save a Copy's Alpha Channels option counts the Quick Mask as an alpha channel (#19865): off,
//! a PSD, PSB or layered TIFF copy holds neither the Quick Mask nor the other alpha channels and
//! reopens out of Quick Mask; on, it reopens in Quick Mask as before.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, ColorIndicates, Document, Layer, LayerContent, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::drop_alpha_channels_for_copy;
use crate::{ExportOptions, export, import};

const FILES: [(&str, bool); 3] = [("copy.psd", false), ("copy.psb", false), ("copy.tif", true)];

fn mask(doc: &Document, area: Rect) -> Surface {
    let mut s = Surface::new(PixelFormat::GRAY8);
    s.write_region(doc.bounds(), &vec![0.0; doc.size.area() as usize]);
    s.write_region(area, &vec![1.0; (area.width() * area.height()) as usize]);
    s
}

/// A layered RGB document in Quick Mask over 20,10-60,30, with a non-default overlay, and an
/// extra alpha channel "Alpha 1" when `alpha_1`.
fn in_quick_mask(alpha_1: bool) -> Document {
    let mut doc = Document::with_background("copy", Size::new(80, 40), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    let mut px = Surface::new(doc.pixel_format());
    px.write_region(Rect::new(0, 0, 40, 40), &vec![0.8; 40 * 40 * doc.pixel_format().channels()]);
    doc.layers.push(Layer::new("Layer 1", LayerContent::Raster(px)));
    if alpha_1 {
        doc.channels.push(AlphaChannel::new("Alpha 1", mask(&doc, Rect::new(0, 0, 10, 10))));
    }
    let mut q = AlphaChannel::new("Quick Mask", mask(&doc, Rect::new(20, 10, 60, 30)));
    q.color = Color::rgb(0.0, 1.0, 0.0);
    q.opacity = 0.3;
    q.indicates = ColorIndicates::SelectedAreas;
    doc.quick_mask = Some(q);
    doc
}

fn save_and_reopen(doc: &Document, file: &str, tiff_layers: bool) -> Document {
    let saved = export(doc, file, &ExportOptions { tiff_layers, ..Default::default() }).unwrap_or_else(|e| panic!("{file}: {e}"));
    import(file, &saved.bytes).unwrap_or_else(|e| panic!("{file}: {e}")).document
}

#[test]
fn alpha_channels_off_drops_the_quick_mask_and_alpha_channels() {
    for alpha_1 in [false, true] {
        for (file, tiff_layers) in FILES {
            let mut copy = in_quick_mask(alpha_1);
            // The Quick Mask alone is enough for the option to apply.
            assert!(drop_alpha_channels_for_copy(&mut copy, file, tiff_layers), "{file}");
            let back = save_and_reopen(&copy, file, tiff_layers);
            assert!(back.quick_mask.is_none(), "{file}: reopened in Quick Mask");
            assert!(back.channels.is_empty(), "{file}: {:?}", back.channels.iter().map(|c| &c.name).collect::<Vec<_>>());
            assert!(back.selection.is_none(), "{file}");
            assert!(back.layers.len() > 1, "{file}: the layers stay");
        }
    }
}

#[test]
fn alpha_channels_on_reopens_in_quick_mask() {
    for (file, tiff_layers) in FILES {
        let doc = in_quick_mask(true);
        let back = save_and_reopen(&doc, file, tiff_layers);
        let (q, saved) = (back.quick_mask.as_ref().unwrap_or_else(|| panic!("{file}: not in Quick Mask")), doc.quick_mask.as_ref().unwrap());
        assert_eq!(q.surface.read_region(back.bounds()), saved.surface.read_region(doc.bounds()), "{file}");
        assert_eq!(q.indicates, saved.indicates, "{file}");
        assert!((q.opacity - saved.opacity).abs() < 0.01, "{file}");
        let (a, b) = (q.color.to_rgb(), saved.color.to_rgb());
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{file}: {a:?} vs {b:?}");
        assert_eq!(back.channels.len(), 1, "{file}: Alpha 1 stays");
    }
}

/// Spot channels have their own option: Alpha Channels off keeps them.
#[test]
fn alpha_channels_off_keeps_spot_channels() {
    let mut copy = in_quick_mask(true);
    let mut spot = AlphaChannel::new("Spot 1", mask(&copy, Rect::new(5, 5, 15, 15)));
    spot.spot = Some((Color::rgb(1.0, 0.0, 1.0), 0.0));
    copy.channels.push(spot);
    assert!(drop_alpha_channels_for_copy(&mut copy, "copy.psd", false));
    let back = save_and_reopen(&copy, "copy.psd", false);
    assert!(back.quick_mask.is_none());
    assert_eq!(back.channels.len(), 1);
    assert!(back.channels[0].spot.is_some());
}

/// Not measured: a flat TIFF and a PDF keep today's behaviour.
#[test]
fn unmeasured_files_keep_their_channels() {
    for (file, tiff_layers) in [("copy.tif", false), ("copy.pdf", false)] {
        let doc = in_quick_mask(true);
        let mut copy = doc.clone();
        assert!(!drop_alpha_channels_for_copy(&mut copy, file, tiff_layers), "{file}");
        assert_eq!(copy, doc, "{file}");
    }
}
