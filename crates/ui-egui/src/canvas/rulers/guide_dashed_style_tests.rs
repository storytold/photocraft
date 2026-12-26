//! #18989: Guides › Style › Dashed Lines draws one screen pixel on, one off. Over the image the gaps show the image;
//! on the pasteboard they are black, as measured in the reference application. Lines stays a solid line.

use std::collections::BTreeMap;

use egui::{Color32, Pos2, Rect, Shape, vec2};
use photocraft_engine::prefs::GuideLineStyle;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;

const GUIDE: Color32 = Color32::from_rgb(0xbc, 0x25, 0x4d);
/// The document, 200 × 150 at 100 % in a 400 × 300 view: the canvas spans screen x 100..300, with pasteboard on both
/// sides of a horizontal guide.
const SIZE: [u32; 2] = [200, 150];
const CANVAS_X: [f32; 2] = [100.0, 300.0];

/// An app with one horizontal guide at document y 50 in `style`, Extras and guides shown, rulers off.
fn app_with_guide(style: GuideLineStyle) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": SIZE[0], "height": SIZE[1], "background": "white"})).unwrap();
    app.session.prefs.edit(|prefs| {
        let g = &mut prefs.guides_grid_and_slices;
        g.guide_color = "#bc254d".into();
        g.guide_style = style;
    });
    // A new guide keeps the colour the preference has when it is made (#18988), so the guide comes after it.
    app.run("view.newGuide", json!({"orientation": "horizontal", "position": 50})).unwrap();
    app.ui.extras.rulers = false;
    app.ui.extras.grid = false;
    app.ui.extras.guides = true;
    app.ui.view.extras = true;
    app.ui.view.show.canvas_guides = true;
    app.sync_views();
    let view = &mut app.ui.views[0];
    view.zoom = 1.0;
    view.center = [SIZE[0] as f32 / 2.0, SIZE[1] as f32 / 2.0];
    view.clear_pending();
    app
}

/// Every shape of one canvas pass at one pixel per point.
pub(super) fn draw(app: &mut PhotocraftApp) -> Vec<Shape> {
    let ctx = app.ctx().clone();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0));
    let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
    let view = app.ui.views[0].clone();
    let mut output = ctx.run_ui(input, |ui| {
        crate::canvas::canvas_view(app, ui, CanvasHost::main(0), rect, view.clone(), true);
    });
    output.textures_delta.clear();
    fn flatten(shape: &Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| flatten(&clipped.shape, out)),
            shape => out.push(shape.clone()),
        }
    }
    let mut out = Vec::new();
    output.shapes.iter().for_each(|clipped| flatten(&clipped.shape, &mut out));
    out
}

/// The one-pixel squares of the dashed guide's mesh (a mesh painted only in the guide colour and black), by screen x:
/// their colour.
fn dash_pixels(shapes: &[Shape]) -> BTreeMap<i32, Color32> {
    let mut pixels = BTreeMap::new();
    for shape in shapes {
        let Shape::Mesh(mesh) = shape else { continue };
        let inks = |color: Color32| color == GUIDE || color == Color32::BLACK;
        if !mesh.vertices.iter().any(|v| v.color == GUIDE) || !mesh.vertices.iter().all(|v| inks(v.color)) {
            continue;
        }
        for quad in mesh.vertices.as_chunks::<4>().0 {
            let rect = quad.iter().fold(Rect::NOTHING, |rect, v| rect.union(Rect::from_min_max(v.pos, v.pos)));
            assert!((rect.width() - 1.0).abs() < 1e-3 && (rect.height() - 1.0).abs() < 1e-3, "one screen pixel: {rect:?}");
            pixels.insert(rect.min.x.round() as i32, quad[0].color);
        }
    }
    pixels
}

/// Whether any shape paints in `color`.
pub(super) fn paints(shapes: &[Shape], color: Color32) -> bool {
    shapes.iter().any(|shape| match shape {
        Shape::LineSegment { stroke, .. } => stroke.color == color,
        Shape::Path(path) => path.stroke.color == egui::epaint::ColorMode::Solid(color) || path.fill == color,
        Shape::Rect(rect) => rect.fill == color,
        Shape::Mesh(mesh) => mesh.vertices.iter().any(|v| v.color == color),
        _ => false,
    })
}

#[test]
fn dashed_guides_alternate_every_screen_pixel_with_the_image_on_the_canvas_and_black_on_the_pasteboard() {
    let mut app = app_with_guide(GuideLineStyle::Dashed);
    let pixels = dash_pixels(&draw(&mut app));
    let on_canvas = |x: i32| (CANVAS_X[0] as i32 + 1..CANVAS_X[1] as i32 - 1).contains(&x);
    let on_pasteboard = |x: i32| x < CANVAS_X[0] as i32 - 1 || x > CANVAS_X[1] as i32;
    let canvas_ink: Vec<i32> = pixels
        .iter()
        .filter(|(x, _)| on_canvas(**x))
        .map(|(x, color)| {
            assert_eq!(*color, GUIDE, "nothing black over the image, at x {x}");
            *x
        })
        .collect();
    assert!(canvas_ink.len() > 80, "the guide crosses the canvas: {} dashes", canvas_ink.len());
    assert!(canvas_ink.windows(2).all(|pair| pair[1] - pair[0] == 2), "one pixel on, one showing the image: {canvas_ink:?}");

    let pasteboard: Vec<(i32, Color32)> = pixels.iter().filter(|(x, _)| on_pasteboard(**x)).map(|(x, color)| (*x, *color)).collect();
    assert!(pasteboard.len() > 80, "the guide runs across the pasteboard: {} pixels", pasteboard.len());
    for pair in pasteboard.windows(2).filter(|pair| pair[1].0 - pair[0].0 == 1) {
        let inks = [pair[0].1, pair[1].1];
        assert!(inks.contains(&GUIDE) && inks.contains(&Color32::BLACK), "guide colour and black alternate: {pair:?}");
    }
    for side in
        [pasteboard.iter().filter(|(x, _)| *x < CANVAS_X[0] as i32).collect::<Vec<_>>(), pasteboard.iter().filter(|(x, _)| *x > CANVAS_X[1] as i32).collect()]
    {
        assert!(side.windows(2).all(|pair| pair[1].0 - pair[0].0 == 1), "every pasteboard pixel is painted: {side:?}");
    }
}

#[test]
fn lines_stay_a_solid_guide_with_no_dash_gaps() {
    let mut app = app_with_guide(GuideLineStyle::Lines);
    let shapes = draw(&mut app);
    assert!(dash_pixels(&shapes).is_empty(), "Lines draws no one-pixel dashes");
    assert!(paints(&shapes, GUIDE), "the guide still draws in its colour");
}
