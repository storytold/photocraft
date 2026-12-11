//! #12055: a layer thumbnail averages the pixels each texel covers, so detail finer than a texel
//! still shows instead of vanishing between the pixels at the texel centres.

use craft::layers::ui::thumbs::{LayerThumb, ThumbContents};
use craft::ui::primitives::textures::{ThumbRender, ThumbRequest, ThumbSource};
use egui::ColorImage;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};

use crate::PhotocraftApp;
use crate::panels::layers_tree::PhotoThumbs;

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
