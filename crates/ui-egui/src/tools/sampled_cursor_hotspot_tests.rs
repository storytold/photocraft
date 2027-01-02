//! #19087, #19337: cursor registration follows the painted hotspot on each axis.

use craft::behavior::{Cursor, PaintedCursor};
use craft::ui::canvas_controls::brush::{BrushTipOutline, TipRings};
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_color::PixelFormat;
use photocraft_engine::prefs::PaintingCursor;
use photocraft_paint::brush::{BrushSettings, TipShape};
use photocraft_paint::tile::GrayTile;
use serde_json::json;

use super::{build, paint_format, sync_tip};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

fn patch(w: u32, h: u32, size: f32) -> BrushSettings {
    // Original synthetic interior patch centred on the source's hotspot pixel. Its painted
    // footprint has an independent, exact centre on the pointer in both axes.
    let tile = GrayTile::from_fn(w, h, |x, y| if x.abs_diff(w / 2) <= 3 && y.abs_diff(h / 2) <= 3 { 1.0 } else { 0.0 });
    BrushSettings { size, tip: TipShape::Sampled(tile).into(), ..Default::default() }
}

fn app(depth: u8) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 64, "depth": depth, "background": "white"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    app
}

fn normal(app: &PhotocraftApp) -> TipRings {
    match &app.brush_tip.as_ref().unwrap().1.outline {
        BrushTipOutline::Traced { normal, .. } => normal.clone(),
        other => panic!("a sampled outline: {other:?}"),
    }
}

fn center(rings: &[Vec<egui::Pos2>]) -> [f32; 2] {
    let bounds = rings.iter().flatten().fold(egui::Rect::NOTHING, |bounds, point| bounds.union(egui::Rect::from_min_max(*point, *point)));
    [bounds.center().x, bounds.center().y]
}

#[test]
fn real_cursor_and_native_stroke_share_both_axes_for_an_odd_height_and_an_odd_width() {
    let mut app = app(8);
    app.ui.extras.rulers = false;
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(5);
    h.state_mut().ui.views[0].zoom = 4.0;
    h.state_mut().ui.views[0].center = [32.0, 32.0];
    h.state_mut().ui.views[0].clear_pending();
    for (w, height) in [(10, 9), (9, 10)] {
        *h.state_mut().session.tools.brush = patch(w, height, w.max(height) as f32);
        h.state_mut().session.tools.brush_changed();
        for painting in [PaintingCursor::NormalTip, PaintingCursor::FullSizeTip] {
            h.state_mut().session.prefs.edit(|prefs| prefs.cursors.painting = painting);
            crate::guide_cursor_tests::hover(&mut h, 30.5, 30.5, Modifiers::NONE);
            let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.as_ref()).unwrap();
            let Cursor::Painted(PaintedCursor::Outline { rings, .. }) = cursor else { panic!("a visible sampled cursor: {cursor:?}") };
            let at = center(rings);
            assert!(at[0].abs() < 1e-4 && at[1].abs() < 1e-4, "{w}x{height}, {painting:?}: cursor centre {at:?}");
        }
        tool_event(h.state_mut(), ToolEvent::Down { x: 30.5, y: 30.5, pressure: 1.0 }, Modifiers::NONE);
        tool_event(h.state_mut(), ToolEvent::Up { x: 30.5, y: 30.5 }, Modifiers::NONE);
        let st = h.state().session.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        for y in 24..38 {
            for x in 24..38 {
                assert_eq!(surface.rgba(x, y)[0] < 0.5, (27..34).contains(&x) && (27..34).contains(&y), "{w}x{height} at {x},{y}");
            }
        }
        h.state_mut().run("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn resizing_reuses_the_registered_rings_at_every_size() {
    for (w, h) in [(10, 9), (9, 9)] {
        let mut app = app(8);
        *app.session.tools.brush = patch(w, h, w.max(h) as f32);
        sync_tip(&mut app, None);
        let native = normal(&app);
        // Reduced tips are painted on the same hotspot (#19087), so their outline is the same too.
        for size in [15.0, 5.0, 6.0] {
            app.session.tools.brush.size = size;
            sync_tip(&mut app, None);
            assert!(native.same(&normal(&app)), "{w}x{h}@{size}: resizing updates the diameter without retracing the bitmap");
            assert_eq!(app.brush_tip.as_ref().unwrap().1.diameter, f64::from(size));
            assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0));
            assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0), "{w}x{h}@{size}: registered on the hotspot");
        }
    }
}

#[test]
fn a_fractional_reduced_size_shows_the_whole_pixel_diameter_the_dab_paints() {
    for (w, h) in [(10, 10), (9, 9)] {
        let mut app = app(8);
        *app.session.tools.brush = patch(w, h, 7.0);
        let mut diameter = |size: f32| {
            app.session.tools.brush.size = size;
            // The second pass takes the cached tip.
            sync_tip(&mut app, None);
            sync_tip(&mut app, None);
            app.brush_tip.as_ref().unwrap().1.diameter
        };
        assert_eq!(diameter(7.5), diameter(8.0), "{w}x{h}");
        assert_eq!(diameter(7.4), diameter(7.0), "{w}x{h}");
        assert!(diameter(15.5) > diameter(15.0), "{w}x{h}: enlarged tips are painted at their fractional size");
        // The unmeasured 32-bit path paints the fractional size.
        assert_eq!(build(&patch(w, h, 7.5), Some(PixelFormat::RGBA32F), 0.0).diameter, 7.5);
    }
}

#[test]
fn a_thin_tip_rebuilds_its_outline_when_shrinking_makes_it_rounder() {
    let mut app = app(8);
    *app.session.tools.brush = BrushSettings { roundness: 0.1, ..patch(10, 9, 15.0) };
    sync_tip(&mut app, None);
    let wide = normal(&app);
    app.session.tools.brush.size = 12.0;
    sync_tip(&mut app, None);
    assert!(wide.same(&normal(&app)), "the drawn roundness is the same, so the rings are reused");
    app.session.tools.brush.size = 5.0;
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0));
}

#[test]
fn a_sub_pixel_tip_takes_the_registration_of_the_roundness_as_set() {
    let mut app = app(8);
    *app.session.tools.brush = BrushSettings { roundness: 0.5, ..patch(9, 9, 0.75) };
    sync_tip(&mut app, None);
    // Both settings are drawn at full roundness here, but only the second is painted reduced.
    app.session.tools.brush.roundness = 1.0;
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0));
}

#[test]
fn the_ring_of_a_tip_too_small_to_trace_follows_the_size() {
    let mut app = app(8);
    for size in [10.0, 50.0, 0.75, 0.5] {
        *app.session.tools.brush = patch(1, 1, size);
        sync_tip(&mut app, None);
        assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0), "{size}");
    }
}

#[test]
fn a_tip_too_small_to_trace_shows_the_whole_pixel_size_it_is_painted_at() {
    let corner = |size| {
        let tile = GrayTile::from_fn(2, 2, |x, y| if x == 0 && y == 0 { 1.0 } else { 0.0 });
        BrushSettings { size, tip: TipShape::Sampled(tile).into(), ..Default::default() }
    };
    let ring = build(&corner(1.5), Some(PixelFormat::RGBA8), 0.0);
    assert!(matches!(ring.outline, BrushTipOutline::Round { .. }), "{ring:?}");
    assert_eq!(ring, build(&corner(2.0), Some(PixelFormat::RGBA8), 0.0));
    assert_ne!(ring, build(&corner(1.5), Some(PixelFormat::RGBA32F), 0.0), "a float target is painted at the size as set");
}

#[test]
fn actual_target_depth_and_tool_route_isolate_the_cached_alignment() {
    let mut app = app(32);
    *app.session.tools.brush = patch(10, 9, 10.0);
    assert_eq!(paint_format(&app), Some(PixelFormat::RGBA32F));
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    let st = app.session.active_mut().unwrap();
    let layer = st.active_layer.unwrap();
    std::sync::Arc::make_mut(st.doc_mut()).layer_mut(layer).unwrap().mask = Some(photocraft_doc::LayerMask::reveal_all());
    app.ui.mask_target = true;
    assert_eq!(paint_format(&app), Some(PixelFormat::GRAY8), "the 32-bit document's actual mask is 8-bit");
    sync_tip(&mut app, None);
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.ui.tool = Tool::CloneStamp;
    sync_tip(&mut app, None);
    assert!(paint_format(&app).is_none());
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.ui.tool = Tool::Eraser;
    // Erase to History applies only while its source has the targeted mask (#28521).
    let snapshot = app.run("history.newSnapshot", json!({"name": "Source"})).unwrap()["snapshot"].clone();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.ui.tool_options.erase_to_history = true;
    sync_tip(&mut app, None);
    assert!(paint_format(&app).is_none());
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.ui.tool_options.erase_to_history = false;
    sync_tip(&mut app, None);
    assert_eq!(paint_format(&app), Some(PixelFormat::GRAY8));
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
}

#[test]
fn all_even_and_excluded_settings_keep_their_exact_legacy_rings() {
    let b = patch(10, 9, 15.0);
    let mut dynamics = b.clone();
    dynamics.shape_dynamics.enabled = true;
    dynamics.shape_dynamics.size.jitter = 0.5;
    let mut dual = b.clone();
    dual.dual_brush.enabled = true;
    let grey = GrayTile::from_fn(10, 9, |_, _| 0.75);
    for brush in [
        patch(10, 10, 15.0),
        BrushSettings { angle: 33.0, ..b.clone() },
        BrushSettings { roundness: 0.4, ..b.clone() },
        BrushSettings { flip_x: true, ..b.clone() },
        BrushSettings { flip_y: true, ..b.clone() },
        BrushSettings { aliased: true, ..b.clone() },
        BrushSettings { pressure_size: true, ..b.clone() },
        BrushSettings { tip: TipShape::Sampled(grey).into(), ..b.clone() },
        dynamics,
        dual,
    ] {
        assert_eq!(build(&brush, Some(PixelFormat::RGBA8), 0.0), build(&brush, None, 0.0));
    }
    assert_eq!(build(&b, Some(PixelFormat::RGBA32F), 0.0), build(&b, None, 0.0));
}

#[test]
fn inert_shape_dynamics_reuses_registered_rings_and_jitter_changes_the_cache_gate() {
    let mut app = app(8);
    *app.session.tools.brush = patch(10, 9, 10.0);
    sync_tip(&mut app, None);
    let registered = normal(&app);
    app.session.tools.brush.shape_dynamics.enabled = true;
    sync_tip(&mut app, None);
    assert!(registered.same(&normal(&app)), "enabling inert dynamics leaves static registration and cached rings unchanged");
    app.session.tools.brush.shape_dynamics.size.jitter = 0.5;
    sync_tip(&mut app, None);
    let dynamic = normal(&app);
    assert!(!registered.same(&dynamic), "an effectful slider change invalidates the cache even while enabled stays true");
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.session.tools.brush.shape_dynamics.size.jitter = 0.75;
    sync_tip(&mut app, None);
    assert!(dynamic.same(&normal(&app)), "changes within the legacy gate do not retrace the outline");
    app.session.tools.brush.shape_dynamics.enabled = false;
    sync_tip(&mut app, None);
    assert_eq!(app.session.tools.brush.shape_dynamics.size.jitter, 0.75, "disabling preserves the stored slider setting");
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.session.tools.brush.shape_dynamics.enabled = true;
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.session.tools.brush.shape_dynamics.size.jitter = 0.0;
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0));
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
}

#[test]
fn publishing_a_full_stored_tip_invalidates_registration_and_then_reuses_its_rings() {
    use photocraft_paint::tile::{PREVIEW_SIDE, StoredTile};
    use std::sync::Arc;

    let full = GrayTile::from_fn(10, 9, |x, y| {
        if x == 0 && y == 0 {
            1.0 / 65535.0
        } else if x.abs_diff(5) <= 3 && y.abs_diff(4) <= 3 {
            1.0
        } else {
            0.0
        }
    });
    let preview = full.preview(PREVIEW_SIDE);
    assert!(preview.data.iter().all(|value| *value == 0 || *value == u16::MAX));
    assert!(full.data.iter().any(|value| *value != 0 && *value != u16::MAX));
    let stored = StoredTile { key: "synthetic-lazy-tip".into(), width: 10, height: 9, preview: Arc::new(preview), full: None };
    let mut app = app(8);
    *app.session.tools.brush = BrushSettings { size: 10.0, tip: TipShape::Stored(stored).into(), ..Default::default() };
    assert_eq!(photocraft_paint::outline::sampled_cursor_offset(&app.session.tools.brush, Some(PixelFormat::RGBA8)), Some([0.0, 0.1]));
    sync_tip(&mut app, None);
    let preview_rings = normal(&app);
    sync_tip(&mut app, None);
    assert!(preview_rings.same(&normal(&app)), "an unchanged preview reuses its rings");

    let TipShape::Stored(stored) = &mut *app.session.tools.brush.tip else { panic!("a stored tip") };
    // Match preset-store publication without changing the content key or dimensions.
    stored.full = Some(Arc::new(full));
    assert!(photocraft_paint::outline::sampled_cursor_offset(&app.session.tools.brush, Some(PixelFormat::RGBA8)).is_none());
    sync_tip(&mut app, None);
    let loaded_rings = normal(&app);
    assert!(!preview_rings.same(&loaded_rings), "publishing the full bitmap invalidates the preview registration");
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0), "the grey full bitmap uses the legacy registration");
    sync_tip(&mut app, None);
    assert!(loaded_rings.same(&normal(&app)), "an unchanged loaded bitmap keeps its cached rings");
}

/// #28359: the Full Size ring of a bristle tip depends on the brush size (a bristle is at least a pixel wide), so the held
/// outline is rebuilt when the size changes, not only rescaled.
#[test]
fn a_size_change_rebuilds_the_outline_of_a_bristle_tip() {
    use photocraft_paint::{BristleShape, BristleTip};
    let mut app = app(8);
    let tip = BristleTip { shape: BristleShape::FlatBlunt, thickness: 0.01, stiffness: 1.0, ..Default::default() };
    let mut held = Vec::new();
    for size in [1.0, 300.0, 5.0] {
        *app.session.tools.brush = BrushSettings { size, tip: TipShape::Bristle(tip).into(), ..Default::default() };
        app.session.tools.brush_changed();
        sync_tip(&mut app, None);
        let tip = &app.brush_tip.as_ref().unwrap().1;
        assert_eq!(*tip, build(&app.session.tools.brush, None, 0.0), "size {size}: the held outline is the one built for it");
        held.push(tip.clone());
    }
    assert_ne!(held[0], held[2], "the outline follows more than the diameter");
}

#[test]
fn a_held_stroke_keeps_the_mapping_of_the_angle_it_was_pressed_at() {
    let mut app = app(8);
    *app.session.tools.brush = patch(9, 9, 9.0);
    // Pressed upright, the view turned since: the stroke still paints with the measured mapping.
    app.ui.views[0].rotation = 45.0;
    sync_tip(&mut app, Some(0.0));
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0));
    // Pressed in the turned view, a stroke of the same brush does not.
    sync_tip(&mut app, Some(45.0));
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    // Without a stroke a press now turns the tip with the view.
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
    app.ui.views[0].rotation = 0.0;
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 0.0));
}

#[test]
fn a_tip_the_view_turns_back_to_zero_keeps_the_measured_mapping() {
    let mut app = app(8);
    *app.session.tools.brush = BrushSettings { angle: -45.0, ..patch(9, 9, 9.0) };
    app.ui.views[0].rotation = 45.0;
    sync_tip(&mut app, None);
    let turned = app.brush_tip.as_ref().unwrap().1.clone();
    assert_eq!(turned, build(&app.session.tools.brush, Some(PixelFormat::RGBA8), 45.0));
    assert_ne!(turned, build(&app.session.tools.brush, None, 0.0), "the dab is painted at 0 degrees, registered on the hotspot");
    // The cursor's pose turns the outline back to 0 degrees: its centre is where the upright tip's is.
    let upright = build(&BrushSettings { angle: 0.0, ..patch(9, 9, 9.0) }, Some(PixelFormat::RGBA8), 0.0);
    let centre = |tip: &craft::ui::canvas_controls::brush::BrushTip| match &tip.outline {
        BrushTipOutline::Traced { normal, .. } => {
            let points = normal.rings().iter().flatten().map(|p| [f64::from(p[0]), f64::from(p[1])]).collect::<Vec<_>>();
            let bound = |axis: usize, max: bool| {
                points.iter().map(|p| p[axis]).fold(if max { f64::MIN } else { f64::MAX }, |a, b| if max { a.max(b) } else { a.min(b) })
            };
            [(bound(0, false) + bound(0, true)) / 2.0, (bound(1, false) + bound(1, true)) / 2.0]
        }
        other => panic!("a sampled outline: {other:?}"),
    };
    let pose = craft::ui::canvas_controls::brush::TipPose::pen(45.0, None);
    let [x, y] = centre(&turned);
    let posed = [x * pose.x_axis.x + y * pose.y_axis.x, x * pose.x_axis.y + y * pose.y_axis.y];
    let want = centre(&upright);
    assert!((posed[0] - want[0]).abs() < 1e-3 && (posed[1] - want[1]).abs() < 1e-3, "{posed:?} against {want:?}");
    // A turn that leaves the dab off 0 degrees takes the legacy mapping.
    app.ui.views[0].rotation = 30.0;
    sync_tip(&mut app, None);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None, 0.0));
}
