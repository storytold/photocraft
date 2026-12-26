//! #12055: a layer thumbnail averages up to 4 x 4 evenly spread pixels of each texel, so detail at least a quarter
//! of a texel wide still shows instead of vanishing between the pixels at the texel centres.

use craft::layers::ui::thumbs::{LayerThumb, ThumbContents};
use craft::ui::primitives::textures::{ThumbRender, ThumbRequest, ThumbSource};
use egui::ColorImage;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};

use crate::PhotocraftApp;
use crate::panels::layers_tree::PhotoThumbs;

use super::reduced;

fn thumbnail(app: &PhotocraftApp, layer: LayerId) -> ColorImage {
    let doc = &app.session.active().unwrap().doc;
    let key = LayerThumb::pixels(layer, ThumbContents::EntireDocument);
    let ThumbRender::Ready(image) = PhotoThumbs::new(app, doc).render(&key, &ThumbRequest::for_cell(32.0, 1.0)) else {
        panic!("the Layers thumbnail renders synchronously")
    };
    image
}

/// A 400 x 400 document of `mode` with one layer, holding a 4 px vertical line of `ink` at x 96 with `line`. Each texel
/// of a 32 px thumbnail covers 12.5 px, whose centres fall at x 93 and 106, either side of the line.
fn app_with(mode: ColorMode, ink: &[f32], line: bool) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let format = PixelFormat { mode, sample: SampleType::U8, alpha: true };
    let mut doc = Document::new("Thin line", Size::new(400, 400), format.mode, format.sample);
    let mut layer = Layer::raster("Line", format);
    if line {
        layer.surface_mut().unwrap().fill_rect(Rect::new(96, 0, 100, 400), ink);
    }
    let id = layer.id;
    doc.layers.push(layer);
    app.session.add_document(doc, None);
    (app, id)
}

#[test]
fn a_line_narrower_than_a_texel_shows_in_the_layer_thumbnail() {
    // RGB 8-bit reads the layer straight; grayscale goes through the canvas display transform.
    for (mode, ink) in [(ColorMode::Rgb, &[0.0, 0.0, 0.0, 1.0][..]), (ColorMode::Grayscale, &[0.0, 1.0][..])] {
        let (app, id) = app_with(mode, ink, false);
        let empty = thumbnail(&app, id);
        let (app, id) = app_with(mode, ink, true);
        let lined = thumbnail(&app, id);
        assert_eq!(empty.size, lined.size, "{mode:?}: the line keeps the thumbnail's size");
        assert_ne!(empty.pixels, lined.pixels, "{mode:?}: the line shows in the thumbnail");
    }
}

#[test]
fn a_non_finite_pixel_away_from_the_centre_does_not_spoil_its_texel() {
    // 128 px at side 32: texel 0 averages the pixels (0..4, 0..4); the bad pixel at (0, 0) is not its centre.
    let frame = Rect::new(0, 0, 128, 128);
    for bad in [[f32::NAN, 0.0, 0.0, 0.0], [f32::NAN, f32::NAN, f32::NAN, 1.0], [1.0, 1.0, 1.0, f32::NAN], [f32::INFINITY, 0.0, 0.0, 0.0]] {
        let (w, h, px) = reduced(frame, 32, 1.0, |x, y| if (x, y) == (0, 0) { bad } else { [0.5, 0.5, 0.5, 1.0] });
        assert_eq!((w, h), (32, 32));
        let [r, g, b, a] = px[0];
        let finite = [r, g, b, a].iter().all(|v| v.is_finite());
        assert!(finite, "{bad:?}: the texel stays finite, got {:?}", px[0]);
        if bad[3] == 0.0 || bad[3].is_nan() {
            // The bad sample is transparent, so the other fifteen decide the colour.
            assert!([r, g, b].iter().all(|v| (v - 0.5).abs() < 1e-6), "{bad:?}: the colour stays grey, got {:?}", px[0]);
        }
        assert_eq!(px[1], [0.5, 0.5, 0.5, 1.0], "the next texel is untouched");
    }
}

#[test]
fn bright_32_bit_values_keep_their_range_through_the_average() {
    // 128 px at side 32: texel 0 averages the 16 pixels (0..4, 0..4). Half of them hold 2.0, a value above display
    // white that 32-bit layers keep, and half hold 0.0; the texel is their mean, not the mean of clipped values.
    let frame = Rect::new(0, 0, 128, 128);
    let bright = 2.0;
    let (_, _, px) = reduced(frame, 32, 1.0, |x, _| if x < 2 { [bright, bright, bright, 1.0] } else { [0.0, 0.0, 0.0, 1.0] });
    let mean = (bright * 8.0) / 16.0;
    let [r, g, b, a] = px[0];
    assert_eq!(a, 1.0, "every sample is opaque");
    for v in [r, g, b] {
        assert!((v - mean).abs() < 1e-6, "the texel is the mean of its samples, {mean}, got {:?}", px[0]);
    }
}
