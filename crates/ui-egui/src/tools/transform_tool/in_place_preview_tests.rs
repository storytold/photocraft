//! #17296: a Pass Through group and Content-Aware Scale's layer preview in their place in the layer
//! stack. Each case compares what the open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::{Adjustment, BlendRange, Document, FilterLayer, Layer, LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use serde_json::json;

use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::{cancel, commit, follow_edits, navigator_shapes, styled_composite};

/// A 200 × 160 px document on a white Background with an orange square at 40,40-120,120.
pub(super) fn document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.sync_views();
    add(&mut app, pixels("under", Rect::new(40, 40, 120, 120), [1.0, 0.6, 0.2, 1.0]));
    app
}

pub(super) fn pixels(name: &str, rect: Rect, colour: [f32; 4]) -> Layer {
    let mut l = Layer::raster(name, photocraft_color::PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(rect, &colour);
    l
}

/// Adds `layer` on top of the document and selects it.
pub(super) fn add(app: &mut PhotocraftApp, layer: Layer) -> LayerId {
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

pub(super) fn edit(app: &mut PhotocraftApp, id: LayerId, change: impl FnOnce(&mut Layer)) {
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
pub(super) fn compare(app: &mut PhotocraftApp, zoom: f32) {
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

/// A zoom of 1/3 is no whole step in `f32`, and shows the composite all the same.
#[test]
fn a_box_far_from_the_origin_previews_at_a_third() {
    let mut app = document();
    add(&mut app, group(BlendMode::Multiply, Vec::new()));
    open_box(&mut app);
    move_box(&mut app, 90.0, 85.0);
    assert!(styled_composite(&app, 1.0 / 3.0).is_some());
    compare(&mut app, 1.0 / 3.0);
}

/// Blend If takes the layers under the group into account without a blend mode.
#[test]
fn blend_if_in_the_group_reads_the_layers_under_it() {
    let mut app = document();
    let mut g = group(BlendMode::Normal, Vec::new());
    // Shown over white only, not over the orange square.
    let over_white = BlendRange { black: [200, 200], white: [255, 255] };
    g.children_mut().unwrap()[0].blend_if.set(0, [BlendRange::FULL, over_white]);
    add(&mut app, g);
    open_box(&mut app);
    move_box(&mut app, 40.0, 40.0);
    compare(&mut app, 1.0);
}

/// A Normal child whose shadow blends in Screen meets the layers under the group through the shadow:
/// the compositor draws an effect into the backdrop.
#[test]
fn an_effect_in_the_group_blends_with_the_layers_under_it() {
    let mut app = document();
    let mut g = group(BlendMode::Normal, Vec::new());
    let child = &mut g.children_mut().unwrap()[0];
    let mut shadow = photocraft_doc::Effect::default_drop_shadow();
    if let photocraft_doc::Effect::DropShadow(s) = &mut shadow {
        // A copy of the square 15 px down and to the right, as solid as the square.
        s.common = photocraft_doc::effects::FxCommon::new(BlendMode::Screen, 1.0);
        s.color = photocraft_color::Color::rgb(0.2, 0.2, 0.8);
        (s.distance, s.spread, s.size, s.angle, s.use_global_light) = (15.0, 1.0, 0.0, -45.0, false);
    }
    child.effects.enabled = true;
    child.effects.items = vec![shadow];
    add(&mut app, g);
    open_box(&mut app);
    move_box(&mut app, 40.0, 40.0);
    assert!(styled_composite(&app, 1.0).is_some(), "the shadow meets the layers under the group");
    compare(&mut app, 1.0);
}

/// A filter layer in the group filters the group at its new size: the blur is as wide as after the
/// commit, not scaled with the box.
#[test]
fn a_filter_layer_in_a_scaled_group_previews_as_committed() {
    let mut app = document();
    let blur = FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 4.0}) };
    add(&mut app, group(BlendMode::Normal, vec![Layer::new("blur", LayerContent::Filter(blur))]));
    open_box(&mut app);
    // Three times as wide and high from its top left corner at 20,20.
    app.ui.transform.as_mut().unwrap().edit_box(|b| {
        let [x, y] = [b.quad[0].x, b.quad[0].y];
        for p in &mut b.quad {
            (p.x, p.y) = (x + (p.x - x) * 3.0, y + (p.y - y) * 3.0);
        }
    });
    // Across the scaled square's right edge.
    let points: Vec<(i32, i32)> = (120..160).step_by(2).map(|x| (x, 70)).collect();
    let shown = preview_points(&app, 1.0, &points);
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    let committed: Vec<_> = points.iter().map(|&(x, y)| document_at(&app, x, y)).collect();
    assert!(committed.windows(2).filter(|w| w[0] != w[1]).count() > 2, "the edge is blurred: {committed:?}");
    for ((at, p), c) in points.iter().zip(&shown).zip(&committed) {
        assert!(p.iter().zip(c).all(|(a, b)| a.abs_diff(*b) <= 4), "at {at:?}: preview {p:?}, committed {c:?}");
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

/// A stroked shape whose fill and stroke are drawn apart (a lowered Fill, a layer clipped to it) keeps
/// its size in the reduced composite.
#[test]
fn a_stroked_shape_keeps_its_size_zoomed_out() {
    for clip in [false, true] {
        let mut app = document();
        let shape = json!({"kind": "rect", "rect": [90, 60, 60, 60], "fill": "#22aa44", "stroke": {"width": 8, "color": "#aa2222"}});
        app.session.execute("shape.create", shape).unwrap();
        let id = app.session.active().unwrap().doc.layers.last().unwrap().id;
        if clip {
            let mut l = pixels("clipped", Rect::new(90, 60, 150, 90), [0.9, 0.9, 0.2, 1.0]);
            l.clipped = true;
            add(&mut app, l);
        } else {
            edit(&mut app, id, |l| l.fill_opacity = 0.5);
        }
        add(&mut app, group(BlendMode::Multiply, Vec::new()));
        open_box(&mut app);
        move_box(&mut app, 60.0, 50.0);
        compare(&mut app, 0.5);
    }
}

/// The commit puts a plain move on whole pixels, and the preview shows the group there.
#[test]
fn a_group_moved_by_a_fraction_previews_on_whole_pixels() {
    let mut app = document();
    add(&mut app, group(BlendMode::Multiply, Vec::new()));
    open_box(&mut app);
    move_box(&mut app, 100.25, 0.0);
    // Both sides of the moved square's edges, which a fractional offset would blend.
    let points = [(119, 30), (120, 30), (159, 30), (160, 30)];
    let shown = preview_points(&app, 1.0, &points);
    commit(&mut app);
    for ((x, y), p) in points.into_iter().zip(shown) {
        let committed = document_at(&app, x, y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 2), "at {x},{y}: preview {p:?}, committed {committed:?}");
    }
}

/// A move the commit refuses for its reach leaves the group where it is, zoomed out too, where the
/// reduced group's corner is still within the reach.
#[test]
fn a_move_the_commit_refuses_shows_the_group_in_place() {
    for zoom in [1.0, 0.5] {
        let mut app = document();
        add(&mut app, group(BlendMode::Multiply, Vec::new()));
        let points = [(30, 30), (50, 50), (100, 100), (180, 20)];
        let before = points.map(|(x, y)| document_at(&app, x, y));
        open_box(&mut app);
        move_box(&mut app, 1_500_000.0, 0.0);
        assert_eq!(preview_points(&app, zoom, &points), before, "zoom {zoom}");
        commit(&mut app);
        assert_eq!(points.map(|(x, y)| document_at(&app, x, y)), before, "the commit refuses it");
    }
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

/// A smart object that blends with the layers under its Pass Through group shows without its smart filters while
/// the box is open, also where they moved its pixels out of the box (#25570).
#[test]
fn a_blending_smart_object_in_the_group_previews_without_its_filters() {
    for zoom in [1.0, 0.5] {
        let mut app = document();
        let id = add(&mut app, pixels("blue", Rect::new(20, 20, 60, 60), [0.0, 0.0, 1.0, 1.0]));
        app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.session.execute("filter.other.offset", json!({"horizontal": 100, "undefinedAreas": "transparent"})).unwrap();
        let smart = app.session.active().unwrap().active_layer.unwrap_or(id);
        edit(&mut app, smart, |l| l.blend = BlendMode::Multiply);
        app.session.execute("layer.groupLayers", json!({})).unwrap();
        let g = app.session.active().unwrap().active_layer.unwrap();
        edit(&mut app, g, |l| l.blend = BlendMode::PassThrough);
        open_box(&mut app);
        move_box(&mut app, 0.0, 60.0);
        assert!(styled_composite(&app, zoom).is_some(), "the group is composited in its place");
        let shown = preview_points(&app, zoom, &[(30, 110), (140, 110), (30, 30)]);
        assert_eq!(shown[0], [0, 0, 255, 255], "zoom {zoom}: the source, moved with the box");
        assert_eq!(shown[1], [255, 255, 255, 255], "zoom {zoom}: nothing where the filter would put it");
        assert_eq!(shown[2], [255, 255, 255, 255], "zoom {zoom}: nor where it was");
        cancel(&mut app);
    }
}

/// A smart object in the group that is shown only while the box is open shows without its smart filters too, also
/// where they had moved its pixels into the box from outside it.
#[test]
fn a_smart_object_shown_under_the_open_box_previews_without_its_filters() {
    let mut app = document();
    let id = add(&mut app, pixels("blue", Rect::new(20, 20, 60, 60), [0.0, 0.0, 1.0, 1.0]));
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": 100, "undefinedAreas": "transparent"})).unwrap();
    let smart = app.session.active().unwrap().active_layer.unwrap_or(id);
    edit(&mut app, smart, |l| l.blend = BlendMode::Multiply);
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    let g = app.session.active().unwrap().active_layer.unwrap();
    edit(&mut app, g, |l| {
        l.blend = BlendMode::PassThrough;
        let children = l.children_mut().unwrap();
        children[0].visible = false;
        children.insert(0, pixels("white", Rect::new(110, 10, 190, 70), [1.0; 4]));
    });
    open_box(&mut app);
    move_box(&mut app, 0.0, 60.0);
    let points = [(30, 110), (140, 110)];
    assert_eq!(preview_points(&app, 1.0, &points), [[255; 4]; 2], "hidden");
    edit(&mut app, smart, |l| l.visible = true);
    follow_edits(&mut app);
    let shown = preview_points(&app, 1.0, &points);
    assert_eq!(shown[0], [0, 0, 255, 255], "the source, moved with the box");
    assert_eq!(shown[1], [255; 4], "nothing where the filter would put it");
    cancel(&mut app);
}

/// Adds `layer` as a smart object that multiplies, its filter moving them `by` to the right.
fn add_moved(app: &mut PhotocraftApp, layer: Layer, by: i32) -> LayerId {
    let id = add(app, layer);
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.other.offset", json!({"horizontal": by, "undefinedAreas": "transparent"})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap_or(id);
    edit(app, id, |l| l.blend = BlendMode::Multiply);
    id
}

/// [`add_moved`] with its filtered pixels at 120,20-160,60 and its source far to the left of them.
fn add_far_source(app: &mut PhotocraftApp) -> LayerId {
    let id = add_moved(app, pixels("far", Rect::new(20, 20, 60, 60), [0.0, 0.0, 1.0, 1.0]), 100);
    edit(app, id, |l| {
        let LayerContent::Smart(sm) = &mut l.content else { panic!("expected a Smart Object") };
        sm.transform.m[4] -= 20_000.0;
    });
    id
}

/// Opens the box on the selected layers in a Pass Through group and makes it 60 times as wide from its left edge,
/// which carries a far source past the reach of a transform.
fn widen_group(app: &mut PhotocraftApp) {
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    let g = app.session.active().unwrap().active_layer.unwrap();
    edit(app, g, |l| l.blend = BlendMode::PassThrough);
    open_box(app);
    app.ui.transform.as_mut().unwrap().edit_box(|b| {
        let x = b.quad[0].x;
        for p in &mut b.quad {
            p.x = x + (p.x - x) * 60.0;
        }
    });
}

/// A source that a transform the commit allows would carry too far is not previewed: the group follows the box with
/// its filters instead of staying where it was.
#[test]
fn a_source_too_large_for_the_box_previews_with_its_filters() {
    for zoom in [1.0, 0.5] {
        let mut app = document();
        add_far_source(&mut app);
        widen_group(&mut app);
        assert_eq!(preview_points(&app, zoom, &[(190, 40)]), [[0, 0, 255, 255]], "zoom {zoom}: the group follows the box");
        cancel(&mut app);
    }
}

/// A smart object hidden while the box is open draws nothing, so its source does not keep the others' filters on.
#[test]
fn a_hidden_source_too_large_for_the_box_leaves_the_others_without_filters() {
    let mut app = document();
    let far = add_far_source(&mut app);
    // Its source at 120-130, the filtered pixels at 150-160: 60 times as wide, only the source reaches x 190.
    add_moved(&mut app, pixels("near", Rect::new(120, 20, 130, 60), [0.0, 0.0, 1.0, 1.0]), 30);
    app.session.execute("layer.select", json!({ "layer": far.0, "mode": "add" })).unwrap();
    widen_group(&mut app);
    edit(&mut app, far, |l| l.visible = false);
    follow_edits(&mut app);
    assert_eq!(preview_points(&app, 1.0, &[(190, 40)]), [[0, 0, 255, 255]], "the source of the one still shown");
    cancel(&mut app);
}
