//! #28488: with Fill: Content-Aware Fill nothing is synthesised while the frame is live. The area the crop adds shows
//! the background colour with Delete Cropped Pixels on, and the checkerboard with it off.

use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::Rect as DocRect;
use craft::draw::ui::crop::CropFill;
use egui::{Color32, Pos2, Rect, Shape, pos2, vec2};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::canvas_view;
use crate::canvas::document_display::CanvasHost;
use crate::state::{Tool, View};

const BACKGROUND: Color32 = Color32::from_rgb(255, 0, 255);
const ZOOM: f32 = 0.5;

/// A 400 × 300 document with the Crop tool in its default mode, Fill: Content-Aware Fill, Delete Cropped Pixels on and
/// a background colour no part of the window is drawn in.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.session.tools.background = [1.0, 0.0, 1.0, 1.0];
    app.ui.tool = Tool::Crop;
    app.ui.tool_options.crop.shield.classic_mode = false;
    app.ui.tool_options.crop.delete_pixels = true;
    app.ui.tool_options.crop.fill = CropFill::ContentAware;
    app
}

/// Adds the area of the shapes filled with [`BACKGROUND`] to `area`, in square points.
fn add_filled(shape: &Shape, area: &mut f32) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| add_filled(shape, area)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| add_filled(&clipped.shape, area)),
        Shape::Path(path) if path.fill == BACKGROUND => {
            let next = path.points.iter().cycle().skip(1);
            *area += path.points.iter().zip(next).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>().abs() / 2.0;
        }
        _ => {}
    }
}

/// How many document pixels the canvas draws in the background colour with the live frame at `frame`.
fn filled(app: &mut PhotocraftApp, frame: CropBox) -> f32 {
    let ctx = app.ctx().clone();
    ctx.set_pixels_per_point(1.0);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 600.0));
    let rect = Rect::from_min_size(pos2(40.0, 40.0), vec2(600.0, 500.0));
    let view = View { zoom: ZOOM, center: [200.0, 150.0], doc_size: [400, 300], pending: Vec::new(), ..Default::default() };
    let mut shapes = Vec::new();
    for pass in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
        });
        output.textures_delta.clear();
        shapes = output.shapes;
        // The tool takes a frame once a pass has shown it the document.
        if pass == 0 {
            let _ = app.canvas_tools.crop.tool.crop_to(frame);
        }
    }
    let mut area = 0.0;
    shapes.iter().for_each(|clipped| add_filled(&clipped.shape, &mut area));
    area / (ZOOM * ZOOM)
}

fn extended() -> CropBox {
    CropBox::upright(DocRect::new(0.0, 0.0, 500.0, 300.0))
}

fn turned() -> CropBox {
    CropBox::new(DocRect::new(0.0, 0.0, 500.0, 300.0), 10.0)
}

#[test]
fn the_added_area_is_drawn_in_the_background_colour_until_the_crop_is_applied() {
    for with_layer in [false, true] {
        let mut app = app();
        if with_layer {
            app.run("layer.new.layer", json!({})).unwrap();
        }
        let upright = filled(&mut app, extended());
        // The frame adds a strip of 100 × 300.
        assert!((upright - 30_000.0).abs() < 1_500.0, "pixel layer active {with_layer}: {upright} pixels filled");
        let turned = filled(&mut app, turned());
        assert!(turned > upright, "pixel layer active {with_layer}: the turned frame reaches further out: {turned}");
        let inside = filled(&mut app, CropBox::upright(DocRect::new(50.0, 50.0, 350.0, 250.0)));
        assert_eq!(inside, 0.0, "pixel layer active {with_layer}: a frame inside the canvas adds nothing");
    }
}

#[test]
fn the_added_area_stays_transparent_where_the_background_does_not_fill_it() {
    let mut delete_off = app();
    delete_off.ui.tool_options.crop.delete_pixels = false;

    let mut hidden = app();
    hidden.run("layer.new.layer", json!({})).unwrap();
    hidden.run("layer.setProps", json!({"layer": "Background", "visible": false})).unwrap();

    let mut no_background = app();
    no_background.run("layer.new.layerFromBackground", json!({})).unwrap();

    for (what, app) in [("Delete Cropped Pixels off", &mut delete_off), ("a hidden Background", &mut hidden), ("no Background", &mut no_background)] {
        for frame in [extended(), turned()] {
            assert_eq!(filled(app, frame), 0.0, "{what}: {frame:?}");
        }
    }
}
