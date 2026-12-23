//! #27067: a layer that blends with what is under it keeps its place over a layer being transformed.
//! Each case compares what the open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::{Adjustment, Layer, LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use photocraft_geom::warp::{Warp, WarpStyle};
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

/// Normal and adjustment layers above, alone or in groups, keep the moving texture.
#[test]
fn normal_and_adjustment_layers_above_keep_the_moving_texture() {
    let aboves = [
        vec![band(BlendMode::Normal), invert()],
        vec![grouped(BlendMode::Normal, vec![band(BlendMode::Normal)])],
        vec![grouped(BlendMode::PassThrough, vec![invert()])],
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
