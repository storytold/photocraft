//! Preferences › Interface › Border: Line draws a black line directly outside the canvas in every theme, and leaves the
//! canvas's own edge pixels alone (#25949).

use egui::epaint::{ClippedPrimitive, Primitive};
use serde_json::json;

use super::*;
use crate::theme::AppTheme;

const DOC: [u32; 2] = [200, 120];

/// The canvas of a new white document at 100 % on a display of `ppp`, in `theme`, with Border set to `border`: what is
/// painted, and the view it is painted through.
fn frame(theme: &AppTheme, border: &str, ppp: f32) -> (Vec<ClippedPrimitive>, CanvasView) {
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, theme.clone());
    ctx.set_pixels_per_point(ppp);
    let mut app = PhotocraftApp::with_context(ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": DOC[0], "height": DOC[1], "background": "white"})).unwrap();
    app.run("prefs.set", json!({"path": "interface.canvasBorder", "value": border})).unwrap();
    app.sync_views();
    app.ui.theme = theme.clone();
    app.ui.extras.rulers = false;
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0, 600.0));
    let view = View { zoom: 1.0, center: [100.0, 60.0], doc_size: DOC, ..Default::default() };
    let mut shapes = Vec::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            super::super::canvas_view(&mut app, ui, CanvasHost::main(0), rect, view.clone(), true);
        });
        output.textures_delta.clear();
        assert_eq!(output.pixels_per_point, ppp);
        shapes = output.shapes;
    }
    let shown = active_view(&app).expect("the canvas showed a view");
    (ctx.tessellate(shapes, ppp), shown)
}

/// The colour painted over the last picture (textured mesh) that covers `at`, or over nothing when none does: transparent
/// where the picture itself is on top.
fn colour_over_picture(painted: &[ClippedPrimitive], at: Pos2) -> [f32; 4] {
    let mut colour = [0.0; 4];
    for clipped in painted.iter().filter(|clipped| clipped.clip_rect.contains(at)) {
        let Primitive::Mesh(mesh) = &clipped.primitive else { continue };
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|i| &mesh.vertices[i as usize]);
            let area = |p: Pos2, q: Pos2, r: Pos2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
            let whole = area(a.pos, b.pos, c.pos);
            let weights = [area(at, b.pos, c.pos), area(a.pos, at, c.pos), area(a.pos, b.pos, at)].map(|part| part / whole);
            if whole == 0.0 || weights.iter().any(|&weight| weight < 0.0) {
                continue;
            }
            if mesh.texture_id != egui::TextureId::default() {
                colour = [0.0; 4];
                continue;
            }
            let channel = |i: usize| [a, b, c].iter().zip(weights).map(|(vertex, weight)| f32::from(vertex.color.to_array()[i]) * weight).sum::<f32>();
            let top = [0, 1, 2, 3].map(channel);
            colour = [0, 1, 2, 3].map(|i| top[i] + colour[i] * (1.0 - top[3] / 255.0));
        }
    }
    colour
}

/// The centres of the device pixels `out` pixels past the canvas edge (0 is the first one outside, -1 the canvas's own
/// edge pixel), on each side.
fn edge_pixels(view: &CanvasView, ppp: f32, out: f32) -> [Pos2; 4] {
    let (min, max) = (view.to_screen(Point::ORIGIN), view.to_screen(Point::new(f64::from(DOC[0]), f64::from(DOC[1]))));
    let along = min + egui::vec2(20.5, 20.5) / ppp;
    let off = (out + 0.5) / ppp;
    [egui::pos2(along.x, min.y - off), egui::pos2(along.x, max.y + off), egui::pos2(min.x - off, along.y), egui::pos2(max.x + off, along.y)]
}

#[test]
fn the_line_border_is_black_just_outside_the_canvas_in_every_theme() {
    let near = |got: [f32; 4], want: [f32; 4]| got.iter().zip(want).all(|(got, want)| (got - want).abs() < 1.0);
    let mut cases: Vec<_> = AppTheme::all().into_iter().map(|theme| (theme, 1.0)).collect();
    cases.push((AppTheme::pro_light(), 2.0));
    for (theme, ppp) in cases {
        let case = format!("{} dark {} at {ppp}", theme.id().as_str(), theme.is_dark());
        let (line, view) = frame(&theme, "line", ppp);
        for at in edge_pixels(&view, ppp, 0.0) {
            let got = colour_over_picture(&line, at);
            assert!(near(got, [0.0, 0.0, 0.0, 255.0]), "{case}: the first pixel outside at {at:?} is black: {got:?}");
        }
        for at in edge_pixels(&view, ppp, -1.0) {
            let got = colour_over_picture(&line, at);
            assert!(near(got, [0.0; 4]), "{case}: nothing is painted over the canvas's edge pixel at {at:?}: {got:?}");
        }
    }
}

#[test]
fn no_border_leaves_the_pasteboard_next_to_the_canvas() {
    let (plain, view) = frame(&AppTheme::pro_light(), "none", 1.0);
    for at in edge_pixels(&view, 1.0, 0.0) {
        let got = colour_over_picture(&plain, at);
        assert!(got[..3].iter().any(|&channel| channel > 60.0), "the pasteboard shows at {at:?}: {got:?}");
    }
}
