//! #27067: a layer that blends with what is under it keeps its place over a layer being transformed.
//! Each case compares what the open box shows with the document after the commit.

use craft::ui::canvas::PixelRect;
use photocraft_color::BlendMode;
use photocraft_doc::{Adjustment, BlendRange, Layer, LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use photocraft_geom::warp::{BezierMesh, Warp, WarpStyle};
use serde_json::json;

use super::in_place_preview_tests::{add, compare, document, edit, pixels};
use super::several_preview_stack_order_tests::{document_at, move_box, open_box, over, premultiplied, preview_points, rendered, straight};
use crate::PhotocraftApp;
use crate::tools::transform_tool::preview::StackSource;
use crate::tools::transform_tool::warp::set_warp;
use crate::tools::transform_tool::{follow_edits, navigator_shapes, styled_composite};

/// The moving layer: a blue square at 20,20-80,80.
fn moving() -> Layer {
    pixels("moving", Rect::new(20, 20, 80, 80), [0.3, 0.4, 1.0, 1.0])
}

/// A green band down the middle of the document in `blend`.
fn band(blend: BlendMode) -> Layer {
    let mut l = pixels("band", Rect::new(50, 5, 110, 155), [0.5, 0.9, 0.4, 1.0]);
    l.blend = blend;
    l
}

fn grouped(blend: BlendMode, children: Vec<Layer>) -> Layer {
    let mut g = Layer::group("group", children);
    g.blend = blend;
    g
}

fn invert() -> Layer {
    Layer::new("invert", LayerContent::Adjustment(Adjustment::Invert))
}

/// The document with `moving` under `above`, `moving` selected.
fn stacked(moving: Layer, above: Vec<Layer>) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = document();
    let id = add(&mut app, moving);
    for l in above {
        add(&mut app, l);
    }
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    (app, id)
}

/// What the box does before the preview is compared with the commit.
#[derive(Clone, Copy, Debug)]
enum Drag {
    Open,
    Moved,
    Turned,
}

fn drag(app: &mut PhotocraftApp, how: Drag) {
    match how {
        Drag::Open => {}
        Drag::Moved => move_box(app, 40.0, 30.0),
        Drag::Turned => {
            app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(0.4));
            move_box(app, 40.0, 30.0);
        }
    }
}

fn previews_as_committed(moving: &Layer, above: &[Layer]) {
    for how in [Drag::Open, Drag::Moved, Drag::Turned] {
        for zoom in [1.0, 0.5] {
            let (mut app, _) = stacked(moving.clone(), above.to_vec());
            open_box(&mut app);
            drag(&mut app, how);
            assert!(styled_composite(&app, zoom).is_some(), "{how:?} at {zoom}: composited in its place");
            compare(&mut app, zoom);
        }
    }
}

/// The band multiplies the moving layer and the plain layer between them; the one over the band covers it.
#[test]
fn a_multiply_layer_above_blends_over_the_moving_one() {
    let between = pixels("between", Rect::new(70, 60, 180, 90), [0.9, 0.2, 0.2, 1.0]);
    let over = pixels("over", Rect::new(10, 100, 190, 115), [0.1, 0.1, 0.1, 1.0]);
    previews_as_committed(&moving(), &[between, band(BlendMode::Multiply), over]);
}

#[test]
fn a_blended_group_or_a_blended_layer_in_a_pass_through_group_stays_above() {
    previews_as_committed(&moving(), &[grouped(BlendMode::Multiply, vec![band(BlendMode::Normal)])]);
    previews_as_committed(&moving(), &[grouped(BlendMode::PassThrough, vec![band(BlendMode::Multiply)])]);
}

/// The moving layer keeps its own blend mode, opacity, unlinked mask and style under the band, and an adjustment
/// under the band applies once.
#[test]
fn the_moving_layer_keeps_its_own_look_under_a_blended_layer() {
    let mut l = moving();
    (l.blend, l.opacity) = (BlendMode::Screen, 0.8);
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(Rect::new(0, 70, 200, 85), &[0.0]);
    mask.linked = false;
    l.mask = Some(mask);
    previews_as_committed(&l, &[invert(), band(BlendMode::Multiply)]);

    let mut l = moving();
    l.effects.items = vec![photocraft_doc::Effect::ColorOverlay {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        color: photocraft_color::Color::rgb(0.9, 0.6, 0.1),
    }];
    l.effects.enabled = true;
    previews_as_committed(&l, &[band(BlendMode::Multiply)]);
}

/// With a selection, the part of the layer that stays shows under the moved part and the band, with its linked mask.
/// The masked part lands beside what stays: over it, the moved mask hides that too, which every box shows only once
/// committed.
#[test]
fn selected_pixels_move_under_a_blended_layer() {
    for masked in [false, true] {
        let mut l = moving();
        if masked {
            let mut mask = LayerMask::reveal_all();
            mask.surface.fill_rect(Rect::new(20, 20, 80, 36), &[0.0]);
            l.mask = Some(mask);
        }
        let (mut app, _) = stacked(l, vec![invert(), band(BlendMode::Multiply)]);
        app.session.execute("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 32})).unwrap();
        open_box(&mut app);
        move_box(&mut app, 40.0, if masked { 64.0 } else { 44.0 });
        assert!(styled_composite(&app, 1.0).is_some(), "masked: {masked}");
        compare(&mut app, 1.0);
    }
}

/// #28946: a selected pixel can cross either edge of a fixed path. The path clips the moved
/// pixels in their new position, whether the box covers one layer or several.
#[test]
fn selected_pixels_preview_inside_the_stationary_vector_mask() {
    for several in [false, true] {
        let mut layer = moving();
        let path = photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(52.0, 10.0), (96.0, 10.0), (96.0, 120.0), (52.0, 120.0)])]);
        layer.vector_mask = Some(photocraft_doc::VectorMask::new(path));
        let (mut app, id) = stacked(layer, vec![]);
        if several {
            let other = add(&mut app, pixels("second", Rect::new(8, 24, 16, 44), [1.0, 0.0, 0.0, 1.0]));
            app.session.execute("layer.select", json!({"layer":id.0})).unwrap();
            app.session.execute("layer.select", json!({"layer":other.0,"mode":"add"})).unwrap();
        }
        app.session.execute("select.rect", json!({"x":0,"y":20,"width":80,"height":32})).unwrap();
        open_box(&mut app);
        move_box(&mut app, 40.0, 0.0);
        compare(&mut app, 1.0);
    }
}

/// A box over several layers, whole or by their selected pixels, under the band.
#[test]
fn several_layers_move_under_a_blended_layer() {
    for (selection, zoom) in [(false, 1.0), (true, 1.0), (false, 0.5), (true, 0.5), (false, 0.25), (true, 0.25)] {
        let mut app = document();
        let a = add(&mut app, moving());
        let b = add(&mut app, pixels("second", Rect::new(60, 60, 100, 110), [0.9, 0.3, 0.3, 1.0]));
        add(&mut app, band(BlendMode::Multiply));
        app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
        app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
        if selection {
            app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 72})).unwrap();
        }
        open_box(&mut app);
        assert_eq!(app.ui.transform.as_ref().unwrap().layers.len(), 2);
        move_box(&mut app, 40.0, 24.0);
        assert!(styled_composite(&app, zoom).is_some(), "selection: {selection} at {zoom}");
        compare(&mut app, zoom);
    }
}

/// Each moving layer of a box over several is resampled at the size the composite is made at, not the document's:
/// a drag within its time budget lowers that. An edit made while the box is open shows in the reduced copy.
#[test]
fn several_layers_are_resampled_at_the_scale_of_the_composite() {
    let mut app = document();
    let a = add(&mut app, moving());
    let b = add(&mut app, pixels("second", Rect::new(60, 60, 100, 110), [0.9, 0.3, 0.3, 1.0]));
    let above = add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    open_box(&mut app);
    // The width of each moving layer's pixels in the composite of the whole document at `scale`.
    let sampled = |app: &PhotocraftApp, scale: f64| {
        let source = StackSource::new(app).expect("composited as a stack");
        let side = |v: f64| (v * scale).ceil() as i32;
        let (_, doc, _, _) = source.placed(scale, PixelRect::new(0, 0, side(200.0), side(160.0))).unwrap();
        [a, b].map(|id| doc.layer(id).and_then(Layer::surface).unwrap().content_bounds().width())
    };
    let (full, quarter) = (sampled(&app, 1.0), sampled(&app, 0.25));
    assert!(full.iter().zip(quarter).all(|(full, quarter)| quarter > 0 && quarter * 3 < *full), "full {full:?}, quarter {quarter:?}");
    edit(&mut app, above, |l| l.visible = false);
    follow_edits(&mut app);
    let source = StackSource::new(&app).expect("composited as a stack");
    let (_, doc, _, _) = source.placed(0.25, PixelRect::new(0, 0, 50, 40)).unwrap();
    assert!(!doc.layer(above).unwrap().visible, "the copy follows the edit");
}

/// Warp mode shows the band over the warped layer too.
#[test]
fn a_warped_layer_stays_under_a_blended_layer() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Multiply)]);
    open_box(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    let b = app.ui.transform.as_ref().unwrap().rect_array();
    set_warp(&mut app, Warp::preset(WarpStyle::Arc, 40.0, b));
    assert!(styled_composite(&app, 1.0).is_some());
    compare(&mut app, 1.0);
}

/// A blend mode given to the layer above while the box is open shows from then on, and an adjustment the
/// texels had in them applies once.
#[test]
fn a_blend_mode_set_above_the_open_box_shows() {
    let (mut app, _) = stacked(moving(), vec![invert(), band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    open_box(&mut app);
    move_box(&mut app, 40.0, 30.0);
    assert!(styled_composite(&app, 1.0).is_none(), "drawn as before under Normal and adjustment layers");
    edit(&mut app, above, |l| l.blend = BlendMode::Multiply);
    follow_edits(&mut app);
    compare(&mut app, 1.0);
}

/// Back under a Normal layer the moving pixels are drawn on their own again, with the adjustment over them; a
/// selection's too.
#[test]
fn a_blend_mode_taken_back_above_the_open_box_shows() {
    for selection in [false, true] {
        for opened in [BlendMode::Normal, BlendMode::Multiply] {
            let (mut app, _) = stacked(moving(), vec![invert(), band(opened)]);
            let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
            if selection {
                app.session.execute("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 32})).unwrap();
            }
            open_box(&mut app);
            move_box(&mut app, 40.0, 44.0);
            edit(&mut app, above, |l| l.blend = BlendMode::Multiply);
            follow_edits(&mut app);
            assert!(styled_composite(&app, 1.0).is_some(), "selection: {selection}, opened under {opened:?}");
            if opened == BlendMode::Multiply {
                edit(&mut app, above, |l| l.blend = BlendMode::Normal);
                follow_edits(&mut app);
                assert!(styled_composite(&app, 1.0).is_none(), "selection: {selection}");
            }
            compare(&mut app, 1.0);
        }
    }
}

/// The colour picked while the box is open shows where the selected part of the Background was.
#[test]
fn a_background_colour_picked_under_a_blended_layer_shows() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Multiply)]);
    let background = app.session.active().unwrap().doc.layers.first().unwrap().id;
    app.session.execute("layer.select", json!({ "layer": background.0 })).unwrap();
    app.session.execute("select.rect", json!({"x": 50, "y": 100, "width": 100, "height": 40})).unwrap();
    open_box(&mut app);
    drag(&mut app, Drag::Turned);
    assert!(styled_composite(&app, 1.0).is_some());
    app.session.tools.background = [0.8, 0.1, 0.1, 1.0];
    follow_edits(&mut app);
    compare(&mut app, 1.0);
}

/// Warp's texels of a smart object hold its unlinked mask, which the box's composite lays on instead: what the box
/// showed before Warp does not change what Warp shows.
#[test]
fn warp_shows_the_same_after_the_box_was_shown() {
    let warped = |box_shown: bool| {
        let (mut app, id) = stacked(moving(), vec![band(BlendMode::Multiply)]);
        app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap_or(id);
        edit(&mut app, id, |l| {
            let mut mask = LayerMask::reveal_all();
            mask.surface.fill_rect(Rect::new(0, 60, 200, 160), &[0.0]);
            mask.linked = false;
            l.mask = Some(mask);
        });
        open_box(&mut app);
        if box_shown {
            assert!(styled_composite(&app, 1.0).is_some());
        }
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
        let b = app.ui.transform.as_ref().unwrap().rect_array();
        set_warp(&mut app, Warp::custom(BezierMesh::identity(b, 1, 1).map_points(|[x, y]| [x, y + 30.0]), b));
        styled_composite(&app, 1.0).expect("composited in its place").0.pixels
    };
    assert!(warped(true) == warped(false));
}

/// A warp folded over itself shows both see-through parts, and a flat one no line where its triangles meet.
#[test]
fn a_see_through_layer_folded_by_a_warp_shows_both_parts() {
    for folded in [false, true] {
        let l = pixels("moving", Rect::new(20, 20, 120, 80), [0.3, 0.4, 1.0, 0.5]);
        let (mut app, _) = stacked(l, vec![band(BlendMode::Multiply)]);
        open_box(&mut app);
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
        let b = app.ui.transform.as_ref().unwrap().rect_array();
        let mut mesh = BezierMesh::identity(b, 1, 1);
        if folded {
            // The right side turned back past the middle.
            mesh = mesh.map_points(|[x, y]| [if x > 100.0 { 40.0 } else { x + (x - 20.0) * 0.8 }, y]);
        }
        set_warp(&mut app, Warp::custom(mesh, b));
        assert!(styled_composite(&app, 1.0).is_some());
        compare(&mut app, 1.0);
    }
}

/// The opacity and style of a layer apply once to its moved pixels and what stays under them.
#[test]
fn several_selected_parts_take_their_layers_look_once() {
    let mut app = document();
    let mut l = moving();
    l.opacity = 0.5;
    l.effects.items = vec![photocraft_doc::Effect::ColorOverlay {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 0.5),
        color: photocraft_color::Color::rgb(0.9, 0.6, 0.1),
    }];
    l.effects.enabled = true;
    let a = add(&mut app, l);
    let b = add(&mut app, pixels("second", Rect::new(110, 20, 150, 80), [0.9, 0.3, 0.3, 1.0]));
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 50})).unwrap();
    open_box(&mut app);
    move_box(&mut app, 12.0, 20.0);
    assert!(styled_composite(&app, 1.0).is_some());
    compare(&mut app, 1.0);
}

/// A stroke outside the selected pixels keeps its width around them in a box made much smaller.
#[test]
fn a_stroke_is_not_cut_at_the_edge_of_a_shrunken_box() {
    let mut app = document();
    let mut l = moving();
    l.effects.items = vec![photocraft_doc::Effect::Stroke(photocraft_doc::StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 16.0,
        position: photocraft_doc::StrokePosition::Outside,
        paint: photocraft_doc::FxPaint::Color(photocraft_color::Color::rgb(0.9, 0.6, 0.1)),
        overprint: false,
        fill: Default::default(),
    })];
    l.effects.enabled = true;
    let a = add(&mut app, l);
    let b = add(&mut app, pixels("second", Rect::new(110, 20, 150, 80), [0.9, 0.3, 0.3, 1.0]));
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 50})).unwrap();
    open_box(&mut app);
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(0.25, 0.25));
    move_box(&mut app, 60.0, 80.0);
    assert!(styled_composite(&app, 1.0).is_some());
    compare(&mut app, 1.0);
}

/// Normal and adjustment layers above, alone or in groups, keep the moving texture.
#[test]
fn normal_and_adjustment_layers_above_keep_the_moving_texture() {
    let aboves = [
        vec![band(BlendMode::Normal), invert()],
        vec![grouped(BlendMode::Normal, vec![band(BlendMode::Normal)])],
        vec![grouped(BlendMode::PassThrough, vec![invert()])],
        vec![band(BlendMode::Normal), grouped(BlendMode::PassThrough, vec![invert()])],
    ];
    for (i, above) in aboves.into_iter().enumerate() {
        let (mut app, _) = stacked(moving(), above);
        open_box(&mut app);
        move_box(&mut app, 40.0, 30.0);
        assert!(styled_composite(&app, 1.0).is_none(), "case {i}");
        compare(&mut app, 1.0);
    }
}

/// Esc brings the document back.
#[test]
fn esc_brings_the_layers_back() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Multiply)]);
    let points = [(30, 30), (60, 60), (100, 90), (150, 20)];
    let before = points.map(|(x, y)| document_at(&app, x, y));
    open_box(&mut app);
    assert_eq!(preview_points(&app, 1.0, &points), before, "the box changes nothing before it moves");
    move_box(&mut app, 40.0, 30.0);
    crate::tools::transform_tool::cancel(&mut app);
    assert_eq!(points.map(|(x, y)| document_at(&app, x, y)), before);
}

/// A smart object (the moving square) in a group at half opacity with a mask, under a Multiply layer.
fn smart_object_in_a_group() -> Box<PhotocraftApp> {
    let child = moving();
    let child_id = child.id;
    let mut group = Layer::group("group", vec![child]);
    group.opacity = 0.5;
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(Rect::new(0, 60, 200, 75), &[0.0]);
    group.mask = Some(mask);
    let mut app = document();
    add(&mut app, group);
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": child_id.0 })).unwrap();
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app
}

/// The texels of a flattened layer come from a render of the layer alone, which keeps the opacity and mask of the
/// groups around it: the composite puts the texels back into those groups, so they are left out of the texels.
#[test]
fn a_flattened_layer_in_a_group_takes_the_groups_look_once() {
    for how in [Drag::Open, Drag::Moved] {
        for zoom in [1.0, 0.5] {
            let mut app = smart_object_in_a_group();
            open_box(&mut app);
            drag(&mut app, how);
            assert!(styled_composite(&app, zoom).is_some(), "{how:?} at {zoom}: composited in its place");
            compare(&mut app, zoom);
        }
    }
}

/// A layer's own split Blend If range is applied by the composite, not by its texels as well.
#[test]
fn a_flattened_layers_blend_if_applies_once() {
    for how in [Drag::Open, Drag::Moved] {
        let (mut app, _) = stacked(moving(), vec![band(BlendMode::Multiply)]);
        app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let id = app.session.active().unwrap().active_layer.unwrap();
        edit(&mut app, id, |l| l.blend_if.set(0, [BlendRange { black: [60, 160], white: [255, 255] }, BlendRange::FULL]));
        open_box(&mut app);
        drag(&mut app, how);
        assert!(styled_composite(&app, 1.0).is_some(), "{how:?}: composited in its place");
        compare(&mut app, 1.0);
    }
}

/// The Navigator draws several moving layers through their stack, with the Normal layer between them and the blended
/// layer over them, as the canvas does.
#[test]
fn the_navigator_composites_several_layers_under_a_blended_layer() {
    let mut app = document();
    let a = add(&mut app, moving());
    let b = add(&mut app, pixels("second", Rect::new(60, 60, 100, 110), [0.9, 0.3, 0.3, 1.0]));
    add(&mut app, pixels("between", Rect::new(70, 60, 180, 90), [0.9, 0.2, 0.2, 1.0]));
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    open_box(&mut app);
    move_box(&mut app, 40.0, 24.0);
    let pv = app.transform_preview.as_ref().unwrap();
    assert!(pv.several.as_ref().is_some_and(|s| s.stack.is_some()), "the box composites its stack");
    let ctx = app.ctx().clone();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 160.0));
    let mut shapes = Vec::new();
    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| shapes = navigator_shapes(&app, ui.ctx(), rect));
    let pv = app.transform_preview.as_ref().unwrap();
    assert_eq!(pv.navigator_styled.get().map(|c| c.builds()), Some(1), "composited for the Navigator, in its own cache");
    let [egui::Shape::Mesh(mesh)] = shapes.as_slice() else { panic!("one composite: {shapes:?}") };
    let image = out.textures_delta.set.get(&mesh.texture_id).and_then(|changes| changes.last()).map(|delta| match &delta.image {
        egui::ImageData::Color(image) => std::sync::Arc::clone(image),
    });
    let image = image.expect("the composite's pixels");
    out.textures_delta.clear();
    // In the moved layers alone, under the band, under the layer between them, and beside them all.
    let points = [(100, 60), (125, 110), (90, 75), (105, 75), (130, 75), (20, 150)];
    let shown = points.map(|(x, y)| {
        let area = mesh.calc_bounds();
        let at = egui::pos2(x as f32 + 0.5, y as f32 + 0.5);
        let under = rendered(&pv.doc, x, y);
        if !area.contains(at) {
            return straight(under);
        }
        let texel = (at - area.min) / area.size() * egui::vec2(image.size[0] as f32, image.size[1] as f32);
        straight(over(premultiplied(image.pixels[texel.y as usize * image.size[0] + texel.x as usize]), under))
    });
    crate::tools::transform_tool::commit(&mut app);
    for ((x, y), p) in points.into_iter().zip(shown) {
        let committed = document_at(&app, x, y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 3), "at {x},{y}: Navigator {p:?}, committed {committed:?}");
    }
}

/// Warp's texels of a smart object with a stored warp are the source without it: a layer over it that comes to
/// blend with it, and goes back, does not replace them with the render that has the warp.
#[test]
fn a_blend_mode_set_above_a_stored_warp_keeps_warps_texels() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": [20, 80, 80, 20, 0.5, 0.5, 0.85], "rect": [20, 20, 80, 80]})).unwrap();
    open_box(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    let size = |app: &PhotocraftApp| {
        let pv = app.transform_preview.as_ref().unwrap();
        (pv.textures.size(), pv.other_texels.as_ref().map(|o| o.texture.size()))
    };
    let (unwarped, boxed) = size(&app);
    assert_eq!(unwarped, [60, 60], "Warp shows the source without the stored warp");
    assert!(boxed.is_some_and(|b| b[1] > 60), "the box's texels have the warp in them: {boxed:?}");
    for blend in [BlendMode::Multiply, BlendMode::Normal, BlendMode::Multiply] {
        edit(&mut app, above, |l| l.blend = blend);
        follow_edits(&mut app);
        assert_eq!(size(&app), (unwarped, boxed), "{blend:?} above: the texels are Warp's and the box's as before");
    }
}

/// Warp's texels of a smart object carry its unlinked mask, which the box's composite lays on instead: a layer over it
/// that comes to blend with it keeps the mask in Warp's texels and out of the box's.
#[test]
fn a_blend_mode_set_above_warp_keeps_the_unlinked_mask_in_warps_texels() {
    let (mut app, moving_id) = stacked(moving(), vec![band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap_or(moving_id);
    edit(&mut app, id, |l| {
        let mut mask = LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(0, 0, 40, 160), &[0.0]);
        mask.linked = false;
        l.mask = Some(mask);
    });
    open_box(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    // The texels' alpha at the left (masked) and right (shown) of the layer's 20..80 columns.
    let alpha = |texture: &craft::imaging::ui::transform_preview::PreviewTextures| {
        let (image, _) = texture.level_image(0).unwrap();
        let [w, h] = image.size;
        [image.pixels[(h / 2) * w + 5].a(), image.pixels[(h / 2) * w + w - 5].a()]
    };
    for blend in [BlendMode::Multiply, BlendMode::Normal] {
        edit(&mut app, above, |l| l.blend = blend);
        follow_edits(&mut app);
        let pv = app.transform_preview.as_ref().unwrap();
        let kept = pv.other_texels.as_ref().expect("the box's texels are kept for leaving Warp");
        assert_eq!(alpha(&pv.textures), [0, 255], "{blend:?} above: Warp's texels carry the mask");
        assert_eq!(alpha(&kept.texture), [255, 255], "{blend:?} above: the box's texels leave it to the composite");
    }
}

/// The moving layer with a Gradient Overlay laid out over its own pixels, at `angle`.
fn with_a_gradient_overlay(angle: f32) -> Layer {
    let mut l = pixels("moving", Rect::new(20, 20, 120, 80), [0.9, 0.9, 0.9, 1.0]);
    l.effects.items = vec![photocraft_doc::Effect::GradientOverlay {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        gradient: photocraft_doc::Gradient {
            stops: vec![(0.0, photocraft_color::Color::rgb(0.9, 0.1, 0.1)), (1.0, photocraft_color::Color::rgb(0.1, 0.1, 0.9))],
            angle,
            align: true,
            ..Default::default()
        },
        dither: false,
        interpolation: None,
    }];
    l.effects.enabled = true;
    l
}

/// What the box shows at `points` before the commit and the document shows there after it: each within a few levels,
/// which a gradient's colours need, since [`compare`] leaves out the points that are not one colour around.
fn points_match_the_commit(app: &mut PhotocraftApp, zoom: f32, points: &[(i32, i32)]) {
    let shown = preview_points(app, zoom, points);
    crate::tools::transform_tool::commit(app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    for (&(x, y), p) in points.iter().zip(shown) {
        let committed = document_at(app, x, y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 8), "at {x},{y}, zoom {zoom}: preview {p:?}, committed {committed:?}");
    }
}

/// A Gradient Overlay spans all of the layer, also the part that lies past the canvas: the preview keeps it where the
/// commit lays it out, not squeezed into the visible half.
#[test]
fn a_gradient_overlay_spans_a_layer_moved_partly_off_the_canvas() {
    for zoom in [1.0, 0.5] {
        let (mut app, _) = stacked(with_a_gradient_overlay(0.0), vec![band(BlendMode::Multiply)]);
        open_box(&mut app);
        move_box(&mut app, 130.0, 10.0);
        assert!(styled_composite(&app, zoom).is_some(), "composited in its place");
        points_match_the_commit(&mut app, zoom, &[(152, 50), (165, 50), (178, 50), (190, 50)]);
    }
}

/// The gradient of a layer with a selected part spans the moved part and what stays: both are laid out again.
#[test]
fn a_gradient_overlay_spans_the_moved_part_and_what_stays() {
    let (mut app, _) = stacked(with_a_gradient_overlay(90.0), vec![band(BlendMode::Multiply)]);
    app.session.execute("select.rect", json!({"x": 20, "y": 20, "width": 50, "height": 60})).unwrap();
    open_box(&mut app);
    move_box(&mut app, 0.0, 70.0);
    assert!(styled_composite(&app, 1.0).is_some(), "composited in its place");
    // What stays, to the right of the moved part, and the moved part.
    points_match_the_commit(&mut app, 1.0, &[(100, 25), (100, 50), (100, 75), (40, 95), (40, 120), (40, 145)]);
}

/// A box over several layers keeps the gradient of a layer with a selected part whole while it reaches past the canvas.
#[test]
fn a_gradient_overlay_of_a_selected_part_in_a_box_over_several_layers_is_not_cut_at_the_canvas() {
    let mut app = document();
    let a = add(&mut app, with_a_gradient_overlay(0.0));
    let b = add(&mut app, pixels("second", Rect::new(130, 90, 170, 130), [0.9, 0.3, 0.3, 1.0]));
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 85})).unwrap();
    open_box(&mut app);
    assert_eq!(app.ui.transform.as_ref().unwrap().layers.len(), 2);
    move_box(&mut app, 130.0, 0.0);
    assert!(styled_composite(&app, 1.0).is_some(), "composited in its place");
    points_match_the_commit(&mut app, 1.0, &[(152, 50), (165, 50), (178, 50), (190, 50)]);
}

/// The texels in `texture` at full size.
fn texels(texture: &craft::imaging::ui::transform_preview::PreviewTextures) -> egui::ColorImage {
    (*texture.level_image(0).expect("the texels").0).clone()
}

fn menu(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

/// Sets `above` to Multiply and back to Normal under an open ordinary Warp, which keeps showing the texels it had.
fn warps_texels_outlast_a_blend_mode_above(app: &mut PhotocraftApp, above: LayerId) {
    let before = texels(&app.transform_preview.as_ref().unwrap().textures);
    for blend in [BlendMode::Multiply, BlendMode::Normal] {
        edit(app, above, |l| l.blend = blend);
        follow_edits(app);
        assert_eq!(texels(&app.transform_preview.as_ref().unwrap().textures), before, "{blend:?} above");
    }
}

/// An ordinary Warp, over a box that moved first, goes on with the box's texels, the stored warp in them.
#[test]
fn a_blend_mode_set_above_an_ordinary_warp_keeps_the_stored_warp_in_its_texels() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": [20, 80, 80, 20, 0.5, 0.5, 0.85], "rect": [20, 20, 80, 80]})).unwrap();
    open_box(&mut app);
    move_box(&mut app, 10.0, 5.0);
    menu(&mut app, "edit.transform.warp");
    warps_texels_outlast_a_blend_mode_above(&mut app, above);
}

/// The box, and an ordinary Warp after it, show a smart object without its smart filters.
#[test]
fn a_blend_mode_set_above_warp_leaves_the_smart_filters_out_of_its_texels() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("filter.blur.gaussianBlur", json!({"radius": 6})).unwrap();
    open_box(&mut app);
    menu(&mut app, "edit.transform.warp");
    warps_texels_outlast_a_blend_mode_above(&mut app, above);
}

/// The texels of a stored warp's edit that are kept after leaving Warp are read again too: coming back to Warp under a
/// layer that now blends with the moving one, they leave its opacity to the composite.
#[test]
fn a_stored_warps_kept_texels_follow_a_blend_mode_set_after_leaving_warp() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": [20, 80, 80, 20, 0.5, 0.5, 0.85], "rect": [20, 20, 80, 80]})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    edit(&mut app, id, |l| l.opacity = 0.5);
    open_box(&mut app);
    menu(&mut app, "edit.transform.warp");
    crate::tools::transform_tool::leave_warp(&mut app);
    edit(&mut app, above, |l| l.blend = BlendMode::Multiply);
    follow_edits(&mut app);
    menu(&mut app, "edit.transform.warp");
    let shown = texels(&app.transform_preview.as_ref().unwrap().textures);
    assert_eq!(shown.size, [60, 60], "Warp shows the source without the stored warp");
    assert_eq!(shown.pixels.iter().map(|p| p.a()).max(), Some(255), "the composite lays the opacity on once");
}

/// Warp's texels of a stored warp that can't be read again (its source is gone) stay for a Redo into Warp, which shows
/// the source without the warp as before, not the box's texels bent a second time; picking Warp from the menu reads
/// them anew instead of taking the stale ones.
#[test]
fn a_redo_into_a_stored_warp_after_its_source_went_missing_shows_the_source_unwarped() {
    let (mut app, _) = stacked(moving(), vec![band(BlendMode::Normal)]);
    let above = app.session.active().unwrap().doc.layers.last().unwrap().id;
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.session.execute("layer.smartObjects.warp", json!({"style": "cylinder", "values": [20, 80, 80, 20, 0.5, 0.5, 0.85], "rect": [20, 20, 80, 80]})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    open_box(&mut app);
    menu(&mut app, "edit.transform.warp");
    let unwarped = texels(&app.transform_preview.as_ref().unwrap().textures);
    assert_eq!(unwarped.size, [60, 60], "Warp shows the source without the stored warp");
    menu(&mut app, "edit.undo");
    assert!(app.ui.transform.as_ref().unwrap().session.warp().is_none(), "back in the box");
    // The linked file goes missing while the box is open.
    let pv = app.transform_preview.as_mut().unwrap();
    if let Some(photocraft_doc::LayerContent::Smart(sm)) = std::sync::Arc::make_mut(&mut pv.doc).layer_mut(id).map(|l| &mut l.content) {
        sm.cache = None;
        sm.source = photocraft_doc::SmartSource::Linked { path: "missing_source.png".into() };
    }
    for blend in [BlendMode::Multiply, BlendMode::Normal] {
        edit(&mut app, above, |l| l.blend = blend);
        follow_edits(&mut app);
    }
    assert!(app.transform_preview.as_ref().unwrap().other_texels.as_ref().is_some_and(|o| o.stored_warp && o.stale), "Warp's texels are kept, stale");
    menu(&mut app, "edit.redo");
    assert!(app.ui.transform.as_ref().unwrap().session.warp().is_some(), "back in Warp");
    assert_eq!(texels(&app.transform_preview.as_ref().unwrap().textures), unwarped);
}

/// Warp Text's texels leave the warp to the mesh, also when a Redo comes back into Warp after the layer over the type
/// changed while the box was out of it. Type of several lines, whose box Warp keeps, has no texels set aside for that.
#[test]
fn a_redo_into_warp_text_after_a_blend_mode_change_shows_the_type_unwarped() {
    let mut app = document();
    app.session.execute("type.create", json!({"x": 20, "y": 80, "text": "Warp\nText", "size": 40})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("type.warpText", json!({"layer": id.0, "style": "arc", "bend": 60})).unwrap();
    let above = add(&mut app, band(BlendMode::Normal));
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    open_box(&mut app);
    menu(&mut app, "edit.transform.warp");
    let unwarped = texels(&app.transform_preview.as_ref().unwrap().textures);
    menu(&mut app, "edit.undo");
    edit(&mut app, above, |l| l.blend = BlendMode::Multiply);
    follow_edits(&mut app);
    menu(&mut app, "edit.redo");
    assert!(app.ui.transform.as_ref().unwrap().session.warp().is_some(), "back in Warp");
    assert_eq!(texels(&app.transform_preview.as_ref().unwrap().textures), unwarped);
}

/// A layer scaled far past the canvas has millions of pixels out of view: the gradient is still laid out over them all.
#[test]
fn a_gradient_overlay_spans_a_layer_scaled_far_past_the_canvas() {
    for zoom in [1.0, 0.5] {
        let (mut app, _) = stacked(with_a_gradient_overlay(0.0), vec![band(BlendMode::Multiply)]);
        open_box(&mut app);
        app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(40.0, 40.0));
        move_box(&mut app, 700.0, 0.0);
        assert!(styled_composite(&app, zoom).is_some(), "composited in its place");
        points_match_the_commit(&mut app, zoom, &[(10, 50), (40, 50), (130, 50), (190, 50)]);
    }
}

/// A group's Gradient Overlay spans the layer moving out of it and what stays in it, past the box and past the canvas.
#[test]
fn a_gradient_overlay_of_a_group_spans_the_moving_layer_and_the_rest_of_it() {
    let child = pixels("moving", Rect::new(20, 20, 120, 80), [0.9, 0.9, 0.9, 1.0]);
    let id = child.id;
    let mut group = Layer::group("group", vec![child, pixels("stays", Rect::new(20, 100, 90, 140), [0.9, 0.9, 0.9, 1.0])]);
    group.effects = with_a_gradient_overlay(0.0).effects;
    let mut app = document();
    add(&mut app, group);
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    open_box(&mut app);
    move_box(&mut app, 130.0, 0.0);
    assert!(styled_composite(&app, 1.0).is_some(), "composited in its place");
    points_match_the_commit(&mut app, 1.0, &[(30, 120), (45, 120), (155, 50), (190, 50)]);
}

/// A box over several layers composites what stays of a partly selected one past the box too: its gradient spans both.
#[test]
fn a_gradient_overlay_spans_what_stays_past_a_box_over_several_layers() {
    let mut app = document();
    let a = add(&mut app, with_a_gradient_overlay(0.0));
    let b = add(&mut app, pixels("second", Rect::new(30, 90, 60, 130), [0.9, 0.3, 0.3, 1.0]));
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 80, "height": 160})).unwrap();
    open_box(&mut app);
    assert_eq!(app.ui.transform.as_ref().unwrap().layers.len(), 2);
    move_box(&mut app, 0.0, 20.0);
    assert!(styled_composite(&app, 1.0).is_some(), "composited in its place");
    // What stays of the first layer, past the box; and the moved part.
    points_match_the_commit(&mut app, 1.0, &[(112, 30), (115, 50), (118, 70), (30, 90)]);
}

/// The markers of how far a very thin moved layer reaches are looked for in a bounded number of cells, however long it is.
#[test]
fn the_reach_of_a_very_thin_layer_is_looked_for_in_a_bounded_number_of_cells() {
    let cells = std::cell::Cell::new(0);
    let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
    crate::tools::transform_tool::in_place::mark_reach(&mut surface, Rect::new(0, 0, 1, 20_000_000), Rect::new(100, 100, 101, 101), |r, _| {
        cells.set(cells.get().max(i64::from(r.width()) * i64::from(r.height())));
        None
    });
    assert!(cells.get() > 0, "looked at the layer");
    assert!(cells.get() <= 1 << 21, "{} cells at once", cells.get());
}

/// An outside stroke 12 px wide, in one colour or a gradient across the layer's frame.
fn with_an_outside_stroke(mut l: Layer, gradient: bool) -> Layer {
    let red = photocraft_color::Color::rgb(0.9, 0.1, 0.1);
    let paint = if gradient {
        photocraft_doc::FxPaint::Gradient(photocraft_doc::Gradient {
            stops: vec![(0.0, red), (1.0, photocraft_color::Color::rgb(0.1, 0.1, 0.9))],
            angle: 0.0,
            // Aligned, a group's stroke spans the canvas; else the group's frame.
            align: false,
            ..Default::default()
        })
    } else {
        photocraft_doc::FxPaint::Color(red)
    };
    l.effects.items = vec![photocraft_doc::Effect::Stroke(photocraft_doc::StrokeFx {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        size: 12.0,
        position: photocraft_doc::StrokePosition::Outside,
        paint,
        overprint: false,
        fill: Default::default(),
    })];
    l.effects.enabled = true;
    l
}

/// Two layers of a group that moves neither them all nor itself, the group's look on `group`, a blended layer over
/// it, and the box open over the two.
fn two_layers_of(group: impl FnOnce(Layer) -> Layer, stays: Option<Layer>) -> Box<PhotocraftApp> {
    let a = pixels("first", Rect::new(20, 20, 50, 50), [0.9, 0.9, 0.9, 1.0]);
    let b = pixels("second", Rect::new(60, 20, 90, 50), [0.3, 0.9, 0.3, 1.0]);
    let (a_id, b_id) = (a.id, b.id);
    let mut children = vec![a, b];
    children.extend(stays);
    let mut app = document();
    add(&mut app, group(Layer::group("group", children)));
    add(&mut app, band(BlendMode::Multiply));
    app.session.execute("layer.select", json!({ "layer": a_id.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b_id.0, "mode": "add" })).unwrap();
    open_box(&mut app);
    assert!(app.transform_preview.as_ref().unwrap().several.as_ref().is_some_and(|s| s.stack.is_some()), "composited as a stack");
    app
}

/// A group's outside stroke in a gradient is laid out anew around a layer that stays too, where it lies outside that
/// layer's own pixels.
#[test]
fn a_groups_gradient_stroke_follows_two_moving_layers_around_the_one_that_stays() {
    let mut app = two_layers_of(|g| with_an_outside_stroke(g, true), Some(pixels("stays", Rect::new(20, 110, 60, 135), [0.9, 0.9, 0.9, 1.0])));
    move_box(&mut app, 90.0, 0.0);
    // The stroke left of, under and right of what stays; and around a moved layer.
    points_match_the_commit(&mut app, 1.0, &[(12, 120), (40, 142), (66, 120), (103, 35), (186, 35)]);
}

/// The same for what a layer that stays draws around itself: the group's gradient colours that as well.
#[test]
fn a_groups_gradient_covers_the_stroke_of_a_layer_that_stays() {
    let stays = with_an_outside_stroke(pixels("stays", Rect::new(20, 110, 60, 135), [0.9, 0.9, 0.9, 1.0]), false);
    let overlay = with_a_gradient_overlay(0.0).effects;
    let mut app = two_layers_of(
        |mut g| {
            g.effects = overlay;
            g
        },
        Some(stays),
    );
    move_box(&mut app, 90.0, 0.0);
    points_match_the_commit(&mut app, 1.0, &[(12, 120), (40, 142), (66, 120), (125, 35), (165, 35)]);
}

/// A group's style is drawn around layers moving whole at its own size, however small the box gets.
#[test]
fn a_groups_stroke_is_not_cut_around_two_shrunken_layers() {
    let mut app = two_layers_of(|g| with_an_outside_stroke(g, false), None);
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(0.25, 0.25));
    // The two shrink to about 46-64 x 31-39.
    points_match_the_commit(&mut app, 1.0, &[(37, 35), (72, 35), (50, 22), (50, 47)]);
}

/// Layers moved just past the canvas still draw their group's style into it.
#[test]
fn a_groups_stroke_shows_from_layers_moved_past_the_canvas() {
    let mut app = two_layers_of(|g| with_an_outside_stroke(g, false), None);
    // The second ends 4 px left of the canvas.
    move_box(&mut app, -94.0, 0.0);
    points_match_the_commit(&mut app, 1.0, &[(1, 35), (5, 35), (12, 35)]);
}

/// A mask that hides nothing leaves the gradient of a layer with a selected part laid out over that layer.
#[test]
fn an_empty_unlinked_mask_keeps_the_gradient_of_a_layer_with_a_selected_part() {
    let mut l = with_a_gradient_overlay(0.0);
    let mut mask = LayerMask::reveal_all();
    mask.linked = false;
    l.mask = Some(mask);
    let (mut app, _) = stacked(l, vec![band(BlendMode::Multiply)]);
    app.session.execute("select.rect", json!({"x": 20, "y": 20, "width": 50, "height": 60})).unwrap();
    open_box(&mut app);
    move_box(&mut app, 0.0, 70.0);
    points_match_the_commit(&mut app, 1.0, &[(80, 50), (115, 50), (25, 120), (65, 120)]);
}
