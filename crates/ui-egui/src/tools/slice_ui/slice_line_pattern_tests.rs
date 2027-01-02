//! A user slice's outline is dotted in the slice colour, and the selected slice's frame is drawn in
//! the inverse of the slice colour.

use craft::behavior::CanvasView;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::{CanvasSpace, with_canvas_space};
use egui::epaint::{ColorMode, Shape};
use egui::{Color32, Pos2, RawInput, Rect, Vec2};
use serde_json::json;

use super::*;

const SLICE: Color32 = Color32::from_rgb(0xff, 0x4a, 0x4a);
const INVERSE: Color32 = Color32::from_rgb(0x00, 0xb5, 0xb5);

/// A 100×80 document with one user slice, selected, under the Slice Select tool, in `#ff4a4a`.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app.run("slice.new", json!({"rect": [10, 10, 40, 30]})).unwrap();
    app.session.prefs.edit(|prefs| prefs.guides_grid_and_slices.slice_color = "#ff4a4a".into());
    let number = items(&app).iter().find(|item| item.origin == ItemOrigin::User).unwrap().number;
    app.ui.tool = Tool::SliceSelect;
    app.ui.view.show.slices = true;
    app.ui.slices.selected = Some(number);
    app
}

/// The shapes the slice overlay paints over the document at 1:1, one device pixel per point.
fn painted(app: &mut PhotocraftApp) -> Vec<Shape> {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 80.0));
    let view = CanvasView::new(rect, Point::new(50.0, 40.0), 1.0);
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        with_canvas_space(ui, CanvasSpace::new(view, 1.0), |ui| canvas_controls(ui, app, rect, 0));
    });
    output.textures_delta.clear();
    let mut pending: Vec<Shape> = output.shapes.into_iter().map(|clipped| clipped.shape).collect();
    let mut flat = Vec::new();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Vec(children) => pending.extend(children),
            other => flat.push(other),
        }
    }
    flat
}

/// One-pixel quads painted wholly in `color` (the dots of a dotted outline).
fn dots(shapes: &[Shape], color: Color32) -> Vec<Rect> {
    let mut found = Vec::new();
    for shape in shapes {
        if let Shape::Mesh(mesh) = shape {
            for quad in mesh.vertices.as_chunks::<4>().0 {
                if quad.iter().all(|v| v.color == color) {
                    found.push(Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>()));
                }
            }
        }
    }
    found
}

/// Every stroke colour painted.
fn stroke_colors(shapes: &[Shape]) -> Vec<Color32> {
    let mut colors = Vec::new();
    for shape in shapes {
        match shape {
            Shape::LineSegment { stroke, .. } => colors.push(stroke.color),
            Shape::Path(path) => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    colors.push(color);
                }
            }
            Shape::Rect(rect) => colors.push(rect.stroke.color),
            Shape::Mesh(mesh) => colors.extend(mesh.vertices.iter().map(|v| v.color)),
            _ => {}
        }
    }
    colors
}

#[test]
fn a_user_slice_outline_alternates_slice_colour_pixel_by_pixel() {
    let mut app = app();
    let shapes = painted(&mut app);
    // The slice's top edge runs from x = 10 to x = 50 at y = 10 on screen.
    let mut top: Vec<_> = dots(&shapes, SLICE).into_iter().filter(|dot| (dot.top() - 10.0).abs() < 1.0 && dot.left() >= 10.0 && dot.left() < 50.0).collect();
    top.sort_by(|a, b| a.left().total_cmp(&b.left()));
    assert!(top.len() >= 15, "the top edge is dotted in the slice colour, found {} dots", top.len());
    for pair in top.windows(2) {
        assert!(pair[1].left() - pair[0].left() >= 2.0 - f32::EPSILON, "dots leave a gap pixel between them: {pair:?}");
    }
}

#[test]
fn the_selected_slice_frame_is_the_inverse_of_the_slice_colour() {
    let mut app = app();
    let colors = stroke_colors(&painted(&mut app));
    assert!(colors.contains(&INVERSE), "the selected frame is drawn in {INVERSE:?}; painted colours: {colors:?}");
}
