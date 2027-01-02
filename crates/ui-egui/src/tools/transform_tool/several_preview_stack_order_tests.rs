//! #17842: a box over two layers that are not next to each other keeps an unselected layer between
//! them at its own place in the preview, as the commit does: over the moving layer under it, under
//! the one over it, and blending with them.

use craft::behavior::geometry::Homography;
use craft::behavior::kurbo::{Point, Vec2};
use photocraft_color::BlendMode;
use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::tools::transform_tool::{cancel, commit, styled_composite};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// The issue's document: 1000 × 700 px on a white Background, then from the bottom up A (red,
/// 200,200-500,500), M (green, 350,250-650,550, in `blend`) and T (blue, 500,150-800,450). The
/// `selected` ones of A, M and T (by letter) are selected.
fn document(blend: BlendMode, selected: &str) -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    app.sync_views();
    let mut add = |rect: Rect, colour: [f32; 4], blend: BlendMode| {
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("paint", |doc, l| {
                let l = doc.layer_mut(l.unwrap()).unwrap();
                l.blend = blend;
                l.surface_mut().unwrap().fill_rect(rect, &colour);
                Ok(())
            })
            .unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    };
    let a = add(Rect::new(200, 200, 500, 500), [1.0, 0.0, 0.0, 1.0], BlendMode::Normal);
    let m = add(Rect::new(350, 250, 650, 550), [0.0, 1.0, 0.0, 1.0], blend);
    let t = add(Rect::new(500, 150, 800, 450), [0.0, 0.0, 1.0, 1.0], BlendMode::Normal);
    let ids = [a, m, t];
    let mut first = true;
    for (letter, id) in ['A', 'M', 'T'].into_iter().zip(ids) {
        if selected.contains(letter) {
            let params = if first { json!({"layer": id.0}) } else { json!({"layer": id.0, "mode": "add"}) };
            app.session.execute("layer.select", params).unwrap();
            first = false;
        }
    }
    (app, ids)
}

/// Edit › Free Transform, with its preview ready.
pub(super) fn open_box(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    super::finish_preview(app, &ctx, true);
    assert!(app.transform_preview.as_ref().is_some_and(|pv| pv.ready()), "the preview is ready");
}

/// Moves the box by (`dx`, `dy`), as a drag of it or the options bar's X and Y do.
pub(super) fn move_box(app: &mut PhotocraftApp, dx: f64, dy: f64) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(Vec2::new(dx, dy)));
}

/// Premultiplied `c` drawn over premultiplied `under`.
pub(super) fn over(c: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| c[i] + under[i] * (1.0 - c[3]))
}

/// `c` as premultiplied floats.
pub(super) fn premultiplied(c: egui::Color32) -> [f32; 4] {
    c.to_array().map(|v| f32::from(v) / 255.0)
}

/// The document's straight `[r, g, b, a]` at `(x, y)`, premultiplied.
pub(super) fn rendered(doc: &Document, x: i32, y: i32) -> [f32; 4] {
    let p = photocraft_compose::render(doc, Rect::new(x, y, x + 1, y + 1)).px[0];
    [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]
}

/// `c` (premultiplied) as straight 8-bit RGBA.
pub(super) fn straight(c: [f32; 4]) -> [u8; 4] {
    let a = c[3].clamp(0.0, 1.0);
    let channel = |v: f32| if a > 0.0 { ((v / a).clamp(0.0, 1.0) * 255.0).round() as u8 } else { 0 };
    [channel(c[0]), channel(c[1]), channel(c[2]), (a * 255.0).round() as u8]
}

/// What the open box shows at document point `(x, y)` at `zoom`, painted as the canvas paints it:
/// the document under the box, then the moving pixels (the stack composite when the box makes
/// one, else the moving texture through the box), then the covering layers.
fn preview_at(app: &PhotocraftApp, zoom: f32, x: i32, y: i32) -> [u8; 4] {
    preview_points(app, zoom, &[(x, y)])[0]
}

/// [`preview_at`] for each of `points`, from one composite.
pub(super) fn preview_points(app: &PhotocraftApp, zoom: f32, points: &[(i32, i32)]) -> Vec<[u8; 4]> {
    let composite = styled_composite(app, zoom);
    points.iter().map(|&(x, y)| painted(app, composite.as_ref(), x, y)).collect()
}

/// One point of [`preview_points`].
fn painted(app: &PhotocraftApp, composite: Option<&(egui::ColorImage, craft::imaging::ui::transform_preview::StylePlan)>, x: i32, y: i32) -> [u8; 4] {
    let (t, pv) = (app.ui.transform.as_ref().unwrap(), app.transform_preview.as_ref().unwrap());
    let mut c = rendered(&pv.doc, x, y);
    let moving = match composite {
        Some((image, plan)) => {
            let (wx, wy) = ((f64::from(x) + 0.5) * plan.scale, (f64::from(y) + 0.5) * plan.scale);
            let (wx, wy) = (wx.floor() as i32 - plan.shown.x0, wy.floor() as i32 - plan.shown.y0);
            let inside = wx >= 0 && wy >= 0 && wx < plan.shown.width() && wy < plan.shown.height();
            inside.then(|| image.pixels[wy as usize * image.size[0] + wx as usize])
        }
        None => {
            let (image, uv) = pv.textures.level_image(0).unwrap();
            let to_unit = Homography::unit_to_quad(super::super::draw::texture_quad(t, pv)).and_then(|h| h.inverse()).unwrap();
            let u = to_unit.apply(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5));
            let (tx, ty) = (u.x * f64::from(uv[0]) * image.size[0] as f64, u.y * f64::from(uv[1]) * image.size[1] as f64);
            let inside = tx >= 0.0 && ty >= 0.0 && (tx as usize) < image.size[0] && (ty as usize) < image.size[1];
            inside.then(|| image.pixels[ty as usize * image.size[0] + tx as usize])
        }
    };
    if let Some(m) = moving {
        // The canvas tints the bare texture with the layer's opacity and fill; a composite has them.
        let tint = if composite.is_some() { 1.0 } else { pv.opacity };
        c = over(premultiplied(m).map(|v| v * tint), c);
    }
    if let Some((image, r)) = pv.above.as_ref().and_then(|a| a.shown.as_ref())
        && r.contains(x, y)
    {
        let tx = (x - r.x0) as usize * image.size[0] / r.width() as usize;
        let ty = (y - r.y0) as usize * image.size[1] / r.height() as usize;
        c = over(premultiplied(image.pixels[ty * image.size[0] + tx]), c);
    }
    straight(c)
}

/// The document's straight 8-bit RGBA at `(x, y)`.
pub(super) fn document_at(app: &PhotocraftApp, x: i32, y: i32) -> [u8; 4] {
    straight(rendered(&app.session.active().unwrap().doc, x, y))
}

fn rgb(c: [u8; 4]) -> [u8; 3] {
    [c[0], c[1], c[2]]
}

/// The issue's sample points after a move by (-100, +100), with the colour each shows after the
/// commit with M in Normal mode.
const SAMPLES: [([i32; 2], [u8; 3]); 6] =
    [([375, 400], GREEN), ([375, 575], RED), ([375, 270], GREEN), ([450, 400], BLUE), ([200, 400], RED), ([600, 560], WHITE)];

#[test]
fn a_layer_between_shows_over_the_lower_moving_layer_when_the_box_opens() {
    let (mut app, _) = document(BlendMode::Normal, "AT");
    let before = document_at(&app, 375, 400);
    assert_eq!(rgb(before), GREEN, "M is over A in the document");
    open_box(&mut app);
    assert_eq!(app.ui.transform.as_ref().unwrap().layers.len(), 2, "a box over A and T");
    assert_eq!(preview_at(&app, 1.0, 375, 400), before, "the box changes nothing before it moves");
    assert_eq!(rgb(preview_at(&app, 1.0, 600, 300)), BLUE, "T stays over M");
}

#[test]
fn a_moved_box_previews_what_the_commit_draws() {
    let (mut app, _) = document(BlendMode::Normal, "AT");
    let steps = app.session.active().unwrap().history.past_len();
    open_box(&mut app);
    move_box(&mut app, -100.0, 100.0);
    let shown = preview_points(&app, 1.0, &SAMPLES.map(|([x, y], _)| (x, y)));
    for (([x, y], colour), p) in SAMPLES.iter().zip(&shown) {
        assert_eq!(rgb(*p), *colour, "preview at {x},{y}");
    }
    // Zoomed out, the stack is composited reduced: M still shows over the moved A.
    assert_eq!(rgb(preview_at(&app, 0.5, 375, 400)), GREEN, "zoomed out");
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one history step");
    for (([x, y], _), p) in SAMPLES.iter().zip(&shown) {
        assert_eq!(document_at(&app, *x, *y), *p, "the preview at {x},{y} is the committed pixel");
    }
}

#[test]
fn a_multiply_layer_between_blends_with_the_moved_layer_under_it() {
    let (mut app, _) = document(BlendMode::Multiply, "AT");
    open_box(&mut app);
    move_box(&mut app, -100.0, 100.0);
    let shown = preview_at(&app, 1.0, 375, 400);
    assert_eq!(rgb(shown), BLACK, "green times the moved red");
    assert_eq!(rgb(preview_at(&app, 1.0, 375, 270)), GREEN, "green over white above the moved A");
    commit(&mut app);
    assert_eq!(document_at(&app, 375, 400), shown, "as after the commit");
}

/// Turns the box by 26.6 degrees about its reference point.
fn turn_box(app: &mut PhotocraftApp) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(26.6_f64.to_radians()));
}

/// Away from the edges, where the preview's and the commit's resampling differ, a turned box
/// shows what the commit draws: the turned A under M, the turned T over it.
#[test]
fn a_turned_box_keeps_the_stack_order() {
    let (mut app, _) = document(BlendMode::Normal, "AT");
    open_box(&mut app);
    turn_box(&mut app);
    let points: Vec<(i32, i32)> = (0..1000).step_by(10).flat_map(|x| (0..700).step_by(10).map(move |y| (x, y))).collect();
    let shown = preview_points(&app, 1.0, &points);
    commit(&mut app);
    let st = app.session.active().unwrap();
    let uniform = |x: i32, y: i32| {
        let around = photocraft_compose::render(&st.doc, Rect::new(x - 3, y - 3, x + 4, y + 4));
        around.px.iter().all(|p| p == &around.px[0])
    };
    let mut compared = 0;
    let mut between = 0;
    for ((x, y), p) in points.iter().zip(&shown) {
        if !uniform(*x, *y) {
            continue;
        }
        let committed = document_at(&app, *x, *y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 2), "at {x},{y}: preview {p:?}, committed {committed:?}");
        compared += 1;
        between += usize::from(rgb(committed) == GREEN);
    }
    assert!(compared > 5000 && between > 100, "compared {compared} points, {between} of them on M");
}

/// Esc after a turn brings everything back, with no history step.
#[test]
fn esc_after_a_turn_brings_the_document_back() {
    let (mut app, _) = document(BlendMode::Normal, "AT");
    let steps = app.session.active().unwrap().history.past_len();
    let points: Vec<_> = (0..1000).step_by(50).flat_map(|x| (0..700).step_by(50).map(move |y| (x, y))).collect();
    let before: Vec<_> = points.iter().map(|(x, y)| document_at(&app, *x, *y)).collect();
    open_box(&mut app);
    turn_box(&mut app);
    cancel(&mut app);
    assert!(app.ui.transform.is_none());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "Esc makes no history step");
    let after: Vec<_> = points.iter().map(|(x, y)| document_at(&app, *x, *y)).collect();
    assert_eq!(after, before, "Esc brings everything back");
}

/// Over transparency the composite is drawn over the document under the box, which holds M: a
/// half-opaque M shows once, not twice.
#[test]
fn a_half_opaque_layer_between_shows_once_on_a_transparent_document() {
    let (mut app, [_, m, _]) = document(BlendMode::Normal, "AT");
    app.session
        .edit("background and opacity", |doc, _| {
            doc.layers[0].visible = false;
            doc.layer_mut(m).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
    open_box(&mut app);
    move_box(&mut app, -100.0, 100.0);
    let shown = preview_points(&app, 1.0, &[(375, 270), (375, 400), (600, 560)]);
    commit(&mut app);
    for ((x, y), p) in [(375, 270), (375, 400), (600, 560)].into_iter().zip(shown) {
        let committed = document_at(&app, x, y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 1), "at {x},{y}: preview {p:?}, committed {committed:?}");
    }
}

/// Adjacent selected layers, and one layer, keep the one moving texture: nothing lies between.
#[test]
fn adjacent_layers_and_one_layer_keep_the_moving_texture() {
    for selected in ["AM", "MT", "M"] {
        let (mut app, _) = document(BlendMode::Normal, selected);
        open_box(&mut app);
        assert!(styled_composite(&app, 1.0).is_none(), "{selected}: no stack composite");
        let pv = app.transform_preview.as_ref().unwrap();
        assert!(pv.several.as_ref().is_none_or(|sv| sv.stack.is_none()), "{selected}");
        cancel(&mut app);
    }
}

/// View › Show Active Layer Only (#9705): the stack composite of a box over A and T draws only what the view draws, so
/// the unselected M between them, which the view hides, does not show through the box.
#[test]
fn the_stack_composite_leaves_out_the_layers_show_active_layer_only_hides() {
    let (mut app, [_, _, t]) = document(BlendMode::Normal, "AT");
    assert_eq!(app.session.active().unwrap().active_layer, Some(t), "T is active");
    app.session.execute("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    open_box(&mut app);
    let (image, plan) = styled_composite(&app, 1.0).expect("the box composites the stack");
    let at = |x: i32, y: i32| {
        let (wx, wy) = (x - plan.shown.x0, y - plan.shown.y0);
        image.pixels[wy as usize * image.size[0] + wx as usize].to_srgba_unmultiplied()
    };
    assert_eq!(at(375, 400)[3], 0, "M and A, which the view hides, are not drawn: {:?}", at(375, 400));
    assert_eq!(at(600, 300), [0, 0, 255, 255], "T, the active layer, is");
    cancel(&mut app);
}
