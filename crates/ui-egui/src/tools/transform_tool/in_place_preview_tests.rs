//! #17296: a Pass Through group and Content-Aware Scale's layer preview in their place in the layer
//! stack. Each case compares what the open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use serde_json::json;

use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::{cancel, commit, follow_edits, navigator_shapes, styled_composite};

/// A 200 × 160 px document on a white Background with an orange square at 40,40-120,120.
fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.sync_views();
    add(&mut app, pixels("under", Rect::new(40, 40, 120, 120), [1.0, 0.6, 0.2, 1.0]));
    app
}

fn pixels(name: &str, rect: Rect, colour: [f32; 4]) -> Layer {
    let mut l = Layer::raster(name, photocraft_color::PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(rect, &colour);
    l
}

/// Adds `layer` on top of the document and selects it.
fn add(app: &mut PhotocraftApp, layer: Layer) -> LayerId {
    let id = layer.id;
    app.session
        .edit("add", |doc: &mut Document, _| {
            doc.layers.push(layer);
            Ok(())
        })
        .unwrap();
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    id
}

fn edit(app: &mut PhotocraftApp, id: LayerId, change: impl FnOnce(&mut Layer)) {
    app.session
        .edit("edit", |doc: &mut Document, _| {
            change(doc.layer_mut(id).unwrap());
            Ok(())
        })
        .unwrap();
}

/// A Pass Through group of a blue square at 20,20-60,60 in `blend`, with `more` over it.
fn group(blend: BlendMode, more: Vec<Layer>) -> Layer {
    let mut blue = pixels("blue", Rect::new(20, 20, 60, 60), [0.3, 0.4, 1.0, 1.0]);
    blue.blend = blend;
    let mut children = vec![blue];
    children.extend(more);
    let mut g = Layer::group("group", children);
    g.blend = BlendMode::PassThrough;
    g
}

/// Every fourth pixel whose surroundings are one colour in the committed document: edges are
/// resampled differently by the preview and the commit.
fn compare(app: &mut PhotocraftApp, zoom: f32) {
    let points: Vec<(i32, i32)> = (2..200).step_by(4).flat_map(|x| (2..160).step_by(4).map(move |y| (x, y))).collect();
    let shown = preview_points(app, zoom, &points);
    commit(app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    let doc = app.session.active().unwrap().doc.clone();
    let flat = |x: i32, y: i32| {
        let around = photocraft_compose::render(&doc, Rect::new(x - 3, y - 3, x + 4, y + 4));
        around.px.iter().all(|p| p.iter().zip(&around.px[0]).all(|(a, b)| (a - b).abs() < 1e-3))
    };
    let mut compared = 0;
    for ((x, y), p) in points.into_iter().zip(shown) {
        if x < 4 || y < 4 || x > 195 || y > 155 || !flat(x, y) {
            continue;
        }
        let committed = document_at(app, x, y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 2), "at {x},{y}, zoom {zoom}: preview {p:?}, committed {committed:?}");
        compared += 1;
    }
    assert!(compared > 1000, "compared {compared} points");
}

/// The child's blend mode meets the layers under the group while the box is open.
#[test]
fn a_pass_through_group_blends_with_the_layers_under_it() {
    for zoom in [1.0, 0.5] {
        let mut app = document();
        add(&mut app, group(BlendMode::Multiply, Vec::new()));
        open_box(&mut app);
        move_box(&mut app, 40.0, 40.0);
        compare(&mut app, zoom);
    }
}

#[test]
fn a_turned_and_scaled_group_previews_as_committed() {
    let mut app = document();
    add(&mut app, group(BlendMode::Difference, Vec::new()));
    open_box(&mut app);
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(0.4));
    move_box(&mut app, 35.0, 30.0);
    compare(&mut app, 1.0);
}

/// An adjustment in the group reaches the whole canvas, past the box, and its linked mask moves
/// with the group.
#[test]
fn an_adjustment_in_the_group_reaches_past_the_box() {
    for masked in [false, true] {
        let mut app = document();
        let mut invert = Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert));
        if masked {
            let mut mask = LayerMask::hide_all();
            mask.surface.fill_rect(Rect::new(20, 20, 100, 50), &[1.0]);
            invert.mask = Some(mask);
        }
        add(&mut app, group(BlendMode::Normal, vec![invert]));
        open_box(&mut app);
        move_box(&mut app, 50.0, 24.0);
        let shown = preview_points(&app, 1.0, &[(180, 20)])[0];
        assert_eq!(shown, if masked { [255; 4] } else { [0, 0, 0, 255] }, "past the box (masked: {masked})");
        compare(&mut app, 1.0);
    }
}

/// The group keeps its own opacity and mask, and a layer over it that blends stays over it.
#[test]
fn the_groups_opacity_and_the_layers_over_it_show() {
    let mut app = document();
    let mut g = group(BlendMode::Multiply, Vec::new());
    g.opacity = 0.5;
    let id = add(&mut app, g);
    let mut over = pixels("over", Rect::new(50, 10, 90, 150), [0.5, 0.9, 0.5, 1.0]);
    over.blend = BlendMode::Multiply;
    add(&mut app, over);
    add(&mut app, pixels("cover", Rect::new(10, 90, 190, 110), [0.1, 0.1, 0.1, 1.0]));
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    open_box(&mut app);
    move_box(&mut app, 30.0, 50.0);
    compare(&mut app, 1.0);
}

/// A group that looks the same on its own keeps the one moving texture, until an edit made while
/// the box is open gives a child a blend mode.
#[test]
fn a_group_of_normal_layers_keeps_the_moving_texture() {
    let mut app = document();
    let g = group(BlendMode::Normal, Vec::new());
    let child = g.children().unwrap()[0].id;
    add(&mut app, g);
    open_box(&mut app);
    move_box(&mut app, 40.0, 40.0);
    assert!(styled_composite(&app, 1.0).is_none(), "nothing in it blends with the layers under it");
    edit(&mut app, child, |l| l.blend = BlendMode::Multiply);
    follow_edits(&mut app);
    compare(&mut app, 1.0);
}

/// Opens Content-Aware Scale's box on the active layer, narrows it to half its width from the
/// left edge and waits for the scaled pixels.
fn scale_to_half(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, crate::cas_transform::COMMAND, json!({})).unwrap();
    app.ui.transform.as_mut().unwrap().edit_box(|b| {
        let half = (b.quad[1].x - b.quad[0].x) / 2.0;
        b.quad[1].x -= half;
        b.quad[2].x -= half;
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.transform_preview.as_ref().and_then(|pv| pv.content_aware.as_ref()).is_some_and(|l| l.shown_serial().is_none()) {
        assert!(std::time::Instant::now() < deadline, "no live preview");
        crate::cas_transform::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The scaled layer keeps its blend mode, opacity and mask, under the layers over it.
#[test]
fn content_aware_scale_previews_in_place() {
    for (blend, opacity, masked) in [(BlendMode::Multiply, 1.0, false), (BlendMode::Difference, 0.5, false), (BlendMode::Normal, 1.0, true)] {
        for zoom in [1.0, 0.5] {
            let mut app = document();
            let mut l = pixels("scaled", Rect::new(20, 30, 180, 130), [0.3, 0.4, 1.0, 1.0]);
            (l.blend, l.opacity) = (blend, opacity);
            if masked {
                let mut mask = LayerMask::reveal_all();
                mask.surface.fill_rect(Rect::new(20, 60, 180, 90), &[0.0]);
                l.mask = Some(mask);
            }
            let id = add(&mut app, l);
            let mut over = pixels("over", Rect::new(60, 10, 80, 150), [0.5, 0.9, 0.5, 1.0]);
            over.blend = BlendMode::Multiply;
            add(&mut app, over);
            add(&mut app, pixels("cover", Rect::new(10, 110, 190, 120), [0.1, 0.1, 0.1, 1.0]));
            app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
            scale_to_half(&mut app);
            compare(&mut app, zoom);
        }
    }
}

/// A plain layer's scaled pixels are drawn over the document as they are, at full sharpness.
#[test]
fn a_plain_layer_under_content_aware_scale_keeps_its_texture() {
    let mut app = document();
    add(&mut app, pixels("scaled", Rect::new(20, 30, 180, 130), [0.3, 0.4, 1.0, 1.0]));
    scale_to_half(&mut app);
    assert!(styled_composite(&app, 1.0).is_none());
    compare(&mut app, 1.0);
}

/// The canvas and the Navigator draw the composite, and Esc brings the document back.
#[test]
fn the_canvas_and_the_navigator_draw_the_composite() {
    let mut app = document();
    add(&mut app, group(BlendMode::Multiply, Vec::new()));
    let before = document_at(&app, 50, 50);
    open_box(&mut app);
    move_box(&mut app, 40.0, 40.0);
    let ctx = app.ctx().clone();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 160.0));
    assert!(!navigator_shapes(&app, &ctx, rect).is_empty(), "the Navigator shows the group");
    let builds = |app: &PhotocraftApp| {
        let kept = &app.transform_preview.as_ref().unwrap().in_place;
        [kept.canvas.builds(), kept.navigator.builds()]
    };
    assert_eq!(builds(&app), [0, 1], "composited for the Navigator");
    let mut view = app.ui.views[0].clone();
    view.zoom = 1.0;
    view.center = [100.0, 80.0];
    view.clear_pending();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
        crate::canvas::canvas_view(&mut app, ui, crate::canvas::CanvasHost::main(0), rect, view.clone(), true);
    });
    out.textures_delta.clear();
    assert_eq!(builds(&app), [1, 1], "composited for the canvas");
    cancel(&mut app);
    assert_eq!(document_at(&app, 50, 50), before, "Esc brings the group back");
}
