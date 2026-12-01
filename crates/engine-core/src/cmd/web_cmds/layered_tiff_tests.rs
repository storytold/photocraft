use std::path::Path;

use craft_cms::{Builtin, Profile};
use photocraft_codecs::{ChannelLayout, Image, SampleType as CodecSample};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerMask};
use photocraft_geom::{Rect, Size};
use photocraft_io::ExportOptions;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

const WIDTH: u32 = 32;
const HEIGHT: u32 = 24;
const PATCH: Rect = Rect::new(12, 6, 24, 18);

fn fixture(profile: Builtin) -> Document {
    let mut doc = Document::new("Layered TIFF", Size::new(WIDTH, HEIGHT), ColorMode::Rgb, SampleType::U16);
    doc.icc_profile = Some(profile.profile().to_bytes());
    doc
}

fn open_tiff(dir: &Path, doc: &Document) -> Session {
    // Generate the TIFF and its layer/mask data from original solid colours in this test.
    let path = dir.join("layered.tif");
    let tiff = photocraft_io::export(doc, "layered.tif", &ExportOptions { tiff_layers: true, ..Default::default() }).unwrap();
    std::fs::write(&path, &tiff.bytes).unwrap();
    let mut session = crate::session();
    session.execute("edit.colorSettings", json!({"policyRgb": "preserve", "askOnMismatch": false})).unwrap();
    session.execute("file.openAs", json!({"path": path})).unwrap();
    let opened = &session.active().unwrap().doc;
    assert_eq!(opened.depth, SampleType::U16);
    assert_eq!(opened.layers.len(), 2, "the TIFF opened with its layers");
    assert!(opened.layers[1].mask.as_ref().unwrap().enabled);
    session
}

fn save_png(session: &mut Session, dir: &Path, percent: u32, convert: bool) -> Image {
    let path = dir.join("web.png");
    session
        .execute(
            "file.export.saveForWebLegacy",
            json!({"path": path, "format": "png24", "convertToSrgb": convert, "embedIcc": true, "percent": percent, "resample": "bilinear"}),
        )
        .unwrap();
    let image = photocraft_codecs::decode(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(image.dimensions(), (WIDTH * percent / 100, HEIGHT * percent / 100));
    image.convert(ChannelLayout::Rgba, CodecSample::U8)
}

fn pixel(image: &Image, x: usize, y: usize) -> [u8; 4] {
    let i = (y * image.dimensions().0 as usize + x) * 4;
    image.data()[i..i + 4].try_into().unwrap()
}

fn assert_close(actual: [u8; 4], expected: [u8; 4]) {
    assert!(actual.into_iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 1), "{actual:?} differs from {expected:?}");
}

#[test]
fn layered_tiff_web_profile_conversion_preserves_the_composite() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = fixture(Builtin::LinearSrgb);
    let mut backdrop = Layer::raster("Backdrop", doc.pixel_format());
    let pixels = backdrop.surface_mut().unwrap();
    pixels.fill_rect(Rect::new(4, 0, 8, HEIGHT as i32), &[0.5, 0.5, 0.5, 0.5]);
    pixels.fill_rect(Rect::new(8, 0, WIDTH as i32, HEIGHT as i32), &[0.5, 0.5, 0.5, 1.0]);
    pixels.fill_rect(PATCH, &[1.0, 1.0, 1.0, 1.0]);

    // Half-revealed black over the white patch matches the surrounding gray before conversion.
    let mut removal = Layer::raster("Removal", doc.pixel_format());
    removal.surface_mut().unwrap().fill_rect(PATCH, &[0.0, 0.0, 0.0, 1.0]);
    let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false));
    mask.fill_rect(PATCH, &[0.5]);
    removal.mask = Some(LayerMask { surface: mask, ..LayerMask::hide_all() });
    doc.layers.extend([backdrop, removal]);

    let mut session = open_tiff(dir.path(), &doc);
    let source = session.active().unwrap().doc.clone();
    let control = save_png(&mut session, dir.path(), 100, false);
    let profile = Profile::parse(control.icc.as_deref().unwrap()).unwrap();
    assert!(profile.same_colors(Builtin::LinearSrgb.profile()));
    assert_close(pixel(&control, 18, 12), pixel(&control, 28, 12));

    for percent in [100, 50] {
        let converted = save_png(&mut session, dir.path(), percent, true);
        let profile = Profile::parse(converted.icc.as_deref().unwrap()).unwrap();
        assert!(profile.same_colors(Builtin::Srgb.profile()));

        let x = |source| source * percent as usize / 100;
        let outside = pixel(&converted, x(28), x(12));
        assert!(outside[0] > pixel(&control, 28, 12)[0] + 30, "linear gray is encoded brighter in sRGB");
        assert_close(pixel(&converted, x(18), x(12)), outside);
        assert_close(pixel(&converted, x(6), x(12)), [outside[0], outside[1], outside[2], 128]);
        assert_eq!(pixel(&converted, 0, x(12))[3], 0);
    }
    let path = dir.path().join("web.webp");
    session
        .execute(
            "file.export.saveForWebLegacy",
            json!({"path": path, "format": "webp", "quality": 81, "transparency": false, "convertToSrgb": true, "embedIcc": true}),
        )
        .unwrap();
    let webp = photocraft_codecs::decode(&std::fs::read(path).unwrap()).unwrap().convert(ChannelLayout::Rgba, CodecSample::U8);
    let outside = pixel(&webp, 28, 12);
    let inside = pixel(&webp, 18, 12);
    assert!(inside.into_iter().zip(outside).all(|(a, b)| a.abs_diff(b) <= 4), "WebP patch {inside:?} differs from {outside:?}");

    assert_eq!(session.active().unwrap().doc, source, "export leaves the layered document unchanged");
}

#[test]
fn layered_tiff_web_downscale_keeps_masked_black_out_of_the_composite() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = fixture(Builtin::Srgb);
    let color = [0.25, 0.5, 0.75, 1.0];
    let mut backdrop = Layer::raster("Backdrop", doc.pixel_format());
    backdrop.surface_mut().unwrap().fill_rect(doc.bounds(), &color);

    // Opaque black samples are hidden by the mask. Averaging the colour and mask independently
    // would expose the hidden samples throughout the patch when reducing the image by half.
    let mut removal = Layer::raster("Removal", doc.pixel_format());
    let pixels = removal.surface_mut().unwrap();
    pixels.fill_rect(PATCH, &[0.0, 0.0, 0.0, 1.0]);
    let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false));
    for x in (PATCH.x0..PATCH.x1).step_by(2) {
        let stripe = Rect::new(x, PATCH.y0, x + 1, PATCH.y1);
        pixels.fill_rect(stripe, &color);
        mask.fill_rect(stripe, &[1.0]);
    }
    removal.mask = Some(LayerMask { surface: mask, ..LayerMask::hide_all() });
    doc.layers.extend([backdrop, removal]);

    let mut session = open_tiff(dir.path(), &doc);
    let full = save_png(&mut session, dir.path(), 100, true);
    let expected = pixel(&full, 0, 0);
    assert_close(pixel(&full, 18, 12), expected);
    let half = save_png(&mut session, dir.path(), 50, true);
    for (i, pixel) in half.data().as_chunks::<4>().0.iter().enumerate() {
        assert!((*pixel).into_iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 1), "darkened pixel {i}: {pixel:?}, surrounding {expected:?}");
    }
}
