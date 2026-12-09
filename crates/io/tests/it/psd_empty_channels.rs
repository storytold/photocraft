use crate::common;
use craft_psd::{Compression, PsdFile};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, LayerMask};
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, export};
use photocraft_raster::Surface;

#[test]
fn empty_layer_and_mask_channels_use_raw_without_a_payload() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        for depth in SampleType::ALL {
            let mut doc = Document::new("Empty channels", Size::new(8, 8), mode, depth);
            let format = doc.pixel_format();
            let mut masked = common::raster("Uniform mask", format, Rect::new(0, 0, 3, 3), 1, true);
            masked.mask = Some(LayerMask {
                surface: Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false)),
                enabled: true,
                linked: true,
                density: 1.0,
                feather: 0.0,
            });
            let empty = Layer::new("Empty raster", LayerContent::Raster(Surface::new(format)));
            doc.layers = vec![masked, Layer::group("Group", vec![empty]), Layer::new("Invert", LayerContent::Adjustment(Adjustment::Invert))];

            for ext in ["out.psd", "out.psb"] {
                let bytes = export(&doc, ext, &ExportOptions::default()).unwrap().bytes;
                let file = PsdFile::from_bytes(&bytes).unwrap();
                // Cover the empty raster, both group records, the adjustment without pixels,
                // and the empty user-mask channel on a raster that has pixels.
                for name in ["Empty raster", "</Layer group>", "Group", "Invert", "Uniform mask"] {
                    let layer = file
                        .layers()
                        .iter()
                        .find(|layer| layer.name() == name)
                        .unwrap_or_else(|| panic!("{mode:?} {depth:?} {ext}: missing {name}"));
                    let is_mask = name == "Uniform mask";
                    let mut count = 0;
                    for channel in layer.channels.iter().filter(|channel| !is_mask || channel.id == -2) {
                        count += 1;
                        let rect = layer.channel_rect(channel.id);
                        assert!(rect.width() == 0 || rect.height() == 0, "{mode:?} {depth:?} {ext}: {name} channel {}", channel.id);
                        assert_eq!(channel.compression, Some(Compression::Raw), "{mode:?} {depth:?} {ext}: {name} channel {}", channel.id);
                        assert!(channel.data.is_empty(), "{mode:?} {depth:?} {ext}: {name} channel {}", channel.id);
                    }
                    assert_eq!(count, if is_mask { 1 } else { format.channels() }, "{mode:?} {depth:?} {ext}: {name}");
                }
            }
        }
    }
}
