//! #28449: [`psd_always_has_merged_image`] agrees with what the written file says about its merged image.

use photocraft_doc::{ColorTable, Duotone, DuotoneInk, Size};

use super::*;

fn document(mode: ColorMode, layers: usize) -> Document {
    let mut doc = Document::new("flag", Size::new(4, 3), mode, SampleType::U8);
    for i in 0..layers {
        let mut layer = Layer::raster(format!("Layer {i}"), doc.pixel_format());
        let grey = vec![1.0; doc.pixel_format().channels()];
        layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 4, 3), &grey);
        doc.layers.push(layer);
    }
    doc
}

#[test]
fn the_flag_of_the_file_is_as_predicted_in_every_mode() {
    let mut duotone = document(ColorMode::Duotone, 2);
    duotone.duotone = Some(Duotone { inks: vec![DuotoneInk::new("Black", [0.0; 3]), DuotoneInk::new("Red", [1.0, 0.0, 0.0])], psd_raw: None });
    let mut indexed = document(ColorMode::Indexed, 1);
    indexed.color_table = Some(ColorTable { colors: vec![[0, 0, 0], [255, 255, 255]], transparent: None });
    let mut with_alpha = indexed.clone();
    with_alpha.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", Surface::new(PixelFormat::GRAY8)));
    let documents = [
        ("RGB", document(ColorMode::Rgb, 2)),
        ("CMYK", document(ColorMode::Cmyk, 1)),
        ("no layers", document(ColorMode::Rgb, 0)),
        ("Duotone", duotone),
        ("Duotone without inks", document(ColorMode::Duotone, 2)),
        ("Multichannel", document(ColorMode::Multichannel, 1)),
        ("Bitmap", document(ColorMode::Bitmap, 1)),
        ("Indexed", indexed),
        ("Indexed with an alpha channel", with_alpha),
    ];
    let mut real = 0;
    for (what, doc) in &documents {
        let flag = |maximize: bool| {
            let opts = PsdExportOptions { maximize_compatibility: maximize, ..Default::default() };
            document_to_psd_with(doc, &opts).unwrap().0.has_real_merged_data()
        };
        assert_eq!(flag(true), Some(true), "{what}");
        assert_eq!(flag(false), Some(psd_always_has_merged_image(doc)), "{what}, asked to leave it out");
        real += usize::from(psd_always_has_merged_image(doc));
    }
    assert!((1..documents.len()).contains(&real));
}
