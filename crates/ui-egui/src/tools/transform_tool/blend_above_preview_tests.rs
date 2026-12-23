//! #27067: a layer that blends with what is under it keeps its place over a layer being transformed.
//! Each case compares what the open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::{Adjustment, Layer, LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use photocraft_geom::warp::{BezierMesh, Warp, WarpStyle};
use serde_json::json;

use super::in_place_preview_tests::{add, compare, document, edit, pixels};
use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::warp::set_warp;
use crate::tools::transform_tool::{follow_edits, styled_composite};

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

/// A box over several layers, whole or by their selected pixels, under the band.
#[test]
fn several_layers_move_under_a_blended_layer() {
    for selection in [false, true] {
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
        assert!(styled_composite(&app, 1.0).is_some(), "selection: {selection}");
        compare(&mut app, 1.0);
    }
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
