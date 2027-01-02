//! A layer's thumbnail in the Layers panel shows its transparency over the grid colours of Preferences › Transparency
//! & Gamut, as the canvas does (#21045).

use craft::layers::ui::thumbs::{LayerThumb, ThumbContents};
use craft::ui::list::ThumbSize;
use craft::ui::primitives::textures::{ThumbRender, ThumbRequest, ThumbSource};
use egui::{Color32, ColorImage};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::layers_tree::PhotoThumbs;

const LIGHT: Color32 = Color32::from_rgb(0x33, 0x66, 0x99);
const DARK: Color32 = Color32::from_rgb(0x99, 0x33, 0x11);

fn request() -> ThumbRequest {
    ThumbRequest::for_cell(64.0, 1.0)
}

/// A 64 x 64 document of `mode` and `depth` with an empty layer and a layer that is half-opaque black in its top half,
/// with the grid in custom colours; the empty layer's and the half layer's ids.
fn app(mode: ColorMode, sample: SampleType) -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let hex = |c: Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    let grid = json!({"gridColors": "custom", "customLight": hex(LIGHT), "customDark": hex(DARK)});
    app.run("prefs.set", json!({"path": "transparencyAndGamut", "value": grid})).unwrap();
    let format = PixelFormat { mode, sample, alpha: true };
    let mut doc = Document::new("Grid", Size::new(64, 64), mode, sample);
    let empty = Layer::raster("Empty", format);
    let mut half = Layer::raster("Half", format);
    let black = vec![0.0; format.channels() - 1].into_iter().chain([0.5]).collect::<Vec<_>>();
    half.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 32), &black);
    let ids = (empty.id, half.id);
    doc.layers.extend([empty, half]);
    app.session.add_document(doc, None);
    (app, ids.0, ids.1)
}

fn thumbnail(app: &PhotocraftApp, layer: LayerId) -> ColorImage {
    let doc = &app.session.active().unwrap().doc;
    let key = LayerThumb::pixels(layer, ThumbContents::EntireDocument);
    let ThumbRender::Ready(image) = PhotoThumbs::new(app, doc).render(&key, &request()) else { panic!("the Layers thumbnail renders synchronously") };
    image
}

fn near(a: Color32, b: Color32) -> bool {
    a.to_array().into_iter().zip(b.to_array()).all(|(a, b)| a.abs_diff(b) <= 2)
}

#[test]
fn an_empty_layer_s_thumbnail_shows_both_grid_colours_in_every_document_kind() {
    for (mode, sample) in [(ColorMode::Rgb, SampleType::U8), (ColorMode::Rgb, SampleType::F32), (ColorMode::Grayscale, SampleType::U8)] {
        let (app, empty, _) = app(mode, sample);
        let thumb = thumbnail(&app, empty);
        for cell in [LIGHT, DARK] {
            assert!(thumb.pixels.iter().any(|&p| near(p, cell)), "{mode:?} {sample:?}: the empty layer shows the grid colour {cell:?}");
        }
        assert!(thumb.pixels.iter().all(|&p| near(p, LIGHT) || near(p, DARK)), "{mode:?} {sample:?}: and nothing else");
    }
}

#[test]
fn half_transparent_pixels_darken_the_grid_they_sit_on() {
    let (app, _, half) = app(ColorMode::Rgb, SampleType::U8);
    let thumb = thumbnail(&app, half);
    let row = |y: usize| (0..thumb.size[0]).map(|x| thumb[(x, y)]).collect::<Vec<_>>();
    assert!(row(48).into_iter().all(|p| near(p, LIGHT) || near(p, DARK)), "the clear half shows the grid");
    for p in row(16) {
        assert!(p.a() == 255 && p != Color32::BLACK, "half-opaque black is over the grid, not over nothing: {p:?}");
        assert!(!near(p, LIGHT) && !near(p, DARK), "and darkens it: {p:?}");
    }
}

#[test]
fn a_new_grid_colour_reaches_the_thumbnail() {
    let (mut app, empty, _) = app(ColorMode::Rgb, SampleType::U8);
    let revision = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        PhotoThumbs::new(app, doc).revision(&LayerThumb::pixels(empty, ThumbContents::EntireDocument), &request())
    };
    let before = revision(&app);
    app.run("prefs.set", json!({"path": "transparencyAndGamut", "value": {"gridColors": "light"}})).unwrap();
    assert_ne!(revision(&app), before, "the cached thumbnail follows the new grid colours");
    let thumb = thumbnail(&app, empty);
    assert!(thumb.pixels.iter().all(|&p| !near(p, LIGHT) && !near(p, DARK)), "the old colours are gone");
}

#[test]
fn a_picture_without_a_fit_box_keeps_the_cell_size_whatever_the_layers_thumbnail_size() {
    let (mut app, empty, _) = app(ColorMode::Rgb, SampleType::U8);
    let key = LayerThumb::pixels(empty, ThumbContents::EntireDocument);
    let render = |app: &PhotocraftApp, fitted: bool| {
        let doc = &app.session.active().unwrap().doc;
        let source = if fitted { PhotoThumbs::new(app, doc) } else { PhotoThumbs::without_fit_box(app, doc) };
        let ThumbRender::Ready(image) = source.render(&key, &request()) else { panic!("the thumbnail renders synchronously") };
        image
    };
    app.ui.layers_settings.options.thumbnail_size = ThumbSize::Small;
    let (small, small_fitted) = (render(&app, false), render(&app, true));
    app.ui.layers_settings.options.thumbnail_size = ThumbSize::Large;
    let (large, large_fitted) = (render(&app, false), render(&app, true));
    assert_eq!(small.pixels, large.pixels, "the grid does not follow the Layers panel's thumbnail size");
    assert_ne!(small_fitted.pixels, large_fitted.pixels, "a Layers row's grid does");
}

#[test]
fn with_the_grid_off_transparency_shows_white() {
    let (mut app, empty, _) = app(ColorMode::Rgb, SampleType::U8);
    app.run("prefs.set", json!({"path": "transparencyAndGamut", "value": {"gridSize": "none"}})).unwrap();
    assert!(thumbnail(&app, empty).pixels.iter().all(|&p| p == Color32::WHITE));
}
