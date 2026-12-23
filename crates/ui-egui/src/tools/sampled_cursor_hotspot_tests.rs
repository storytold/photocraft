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
fn real_cursor_and_native_stroke_share_both_axes_for_odd_even_and_mixed_tips() {
    for depth in [8, 16] {
        let mut app = app(depth);
        app.ui.extras.rulers = false;
        let ctx = app.ctx().clone();
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |_| app);
        h.run_steps(5);
        h.state_mut().ui.views[0].zoom = 4.0;
        h.state_mut().ui.views[0].center = [32.0, 32.0];
        h.state_mut().ui.views[0].clear_pending();
        for (w, height) in [(10, 9), (9, 10), (10, 10), (9, 9), (9, 11)] {
            *h.state_mut().session.tools.brush = patch(w, height, w.max(height) as f32);
            h.state_mut().session.tools.brush_changed();
            for painting in [PaintingCursor::NormalTip, PaintingCursor::FullSizeTip] {
                h.state_mut().session.prefs.edit(|prefs| prefs.cursors.painting = painting);
                crate::guide_cursor_tests::hover(&mut h, 30.5, 30.5, Modifiers::NONE);
                let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.as_ref()).unwrap();
                let Cursor::Painted(PaintedCursor::Outline { rings, .. }) = cursor else { panic!("a visible sampled cursor: {cursor:?}") };
                let at = center(rings);
                assert!(at[0].abs() < 1e-4 && at[1].abs() < 1e-4, "{w}x{height}, {depth}-bit, {painting:?}: cursor centre {at:?}");
            }
            tool_event(h.state_mut(), ToolEvent::Down { x: 30.5, y: 30.5, pressure: 1.0 }, Modifiers::NONE);
            tool_event(h.state_mut(), ToolEvent::Up { x: 30.5, y: 30.5 }, Modifiers::NONE);
            let st = h.state().session.active().unwrap();
            let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            for y in 24..38 {
                for x in 24..38 {
                    assert_eq!(surface.rgba(x, y)[0] < 0.5, (27..34).contains(&x) && (27..34).contains(&y), "{w}x{height}, {depth}-bit at {x},{y}");
                }
            }
            h.state_mut().run("edit.undo", json!({})).unwrap();
        }
    }
}

#[test]
fn cache_reuses_enlarged_rings_but_invalidates_at_the_native_size_boundary() {
    for (w, h) in [(10, 9), (9, 9)] {
        check_size_boundary(w, h);
    }
}

fn check_size_boundary(w: u32, h: u32) {
    let mut app = app(8);
    let size = w.max(h) as f32;
    *app.session.tools.brush = patch(w, h, size);
    sync_tip(&mut app);
    let native = normal(&app);
    app.session.tools.brush.size = 15.0;
    sync_tip(&mut app);
    assert!(native.same(&normal(&app)), "enlargement updates diameter, without retracing or reclassifying the bitmap");
    assert_eq!(app.brush_tip.as_ref().unwrap().1.diameter, 15.0);
    app.session.tools.brush.size = 5.0;
    sync_tip(&mut app);
    let reduced = normal(&app);
    assert!(!native.same(&reduced));
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None), "the unmeasured downscaled path stays legacy");
    app.session.tools.brush.size = 6.0;
    sync_tip(&mut app);
    assert!(reduced.same(&normal(&app)));
    app.session.tools.brush.size = size;
    sync_tip(&mut app);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8)));
}

#[test]
fn actual_target_depth_and_tool_route_isolate_the_cached_alignment() {
    let mut app = app(32);
    *app.session.tools.brush = patch(10, 9, 10.0);
    assert_eq!(paint_format(&app), Some(PixelFormat::RGBA32F));
    sync_tip(&mut app);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    let st = app.session.active_mut().unwrap();
    let layer = st.active_layer.unwrap();
    std::sync::Arc::make_mut(st.doc_mut()).layer_mut(layer).unwrap().mask = Some(photocraft_doc::LayerMask::reveal_all());
    app.ui.mask_target = true;
    assert_eq!(paint_format(&app), Some(PixelFormat::GRAY8), "the 32-bit document's actual mask is 8-bit");
    sync_tip(&mut app);
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    app.ui.tool = Tool::CloneStamp;
    sync_tip(&mut app);
    assert!(paint_format(&app).is_none());
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    app.ui.tool = Tool::Eraser;
    app.ui.tool_options.erase_to_history = true;
    sync_tip(&mut app);
    assert!(paint_format(&app).is_none());
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    app.ui.tool_options.erase_to_history = false;
    sync_tip(&mut app);
    assert_eq!(paint_format(&app), Some(PixelFormat::GRAY8));
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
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
        BrushSettings { size: 5.0, ..b.clone() },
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
        assert_eq!(build(&brush, Some(PixelFormat::RGBA8)), build(&brush, None));
    }
    assert_eq!(build(&b, Some(PixelFormat::RGBA32F)), build(&b, None));
}

#[test]
fn inert_shape_dynamics_reuses_registered_rings_and_jitter_changes_the_cache_gate() {
    let mut app = app(8);
    *app.session.tools.brush = patch(10, 9, 10.0);
    sync_tip(&mut app);
    let registered = normal(&app);
    app.session.tools.brush.shape_dynamics.enabled = true;
    sync_tip(&mut app);
    assert!(registered.same(&normal(&app)), "enabling inert dynamics leaves static registration and cached rings unchanged");
    app.session.tools.brush.shape_dynamics.size.jitter = 0.5;
    sync_tip(&mut app);
    let dynamic = normal(&app);
    assert!(!registered.same(&dynamic), "an effectful slider change invalidates the cache even while enabled stays true");
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    app.session.tools.brush.shape_dynamics.size.jitter = 0.75;
    sync_tip(&mut app);
    assert!(dynamic.same(&normal(&app)), "changes within the legacy gate do not retrace the outline");
    app.session.tools.brush.shape_dynamics.enabled = false;
    sync_tip(&mut app);
    assert_eq!(app.session.tools.brush.shape_dynamics.size.jitter, 0.75, "disabling preserves the stored slider setting");
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    app.session.tools.brush.shape_dynamics.enabled = true;
    sync_tip(&mut app);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
    app.session.tools.brush.shape_dynamics.size.jitter = 0.0;
    sync_tip(&mut app);
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, Some(PixelFormat::RGBA8)));
    assert_ne!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None));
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
    sync_tip(&mut app);
    let preview_rings = normal(&app);
    sync_tip(&mut app);
    assert!(preview_rings.same(&normal(&app)), "an unchanged preview reuses its rings");

    let TipShape::Stored(stored) = &mut *app.session.tools.brush.tip else { panic!("a stored tip") };
    // Match preset-store publication without changing the content key or dimensions.
    stored.full = Some(Arc::new(full));
    assert!(photocraft_paint::outline::sampled_cursor_offset(&app.session.tools.brush, Some(PixelFormat::RGBA8)).is_none());
    sync_tip(&mut app);
    let loaded_rings = normal(&app);
    assert!(!preview_rings.same(&loaded_rings), "publishing the full bitmap invalidates the preview registration");
    assert_eq!(app.brush_tip.as_ref().unwrap().1, build(&app.session.tools.brush, None), "the grey full bitmap uses the legacy registration");
    sync_tip(&mut app);
    assert!(loaded_rings.same(&normal(&app)), "an unchanged loaded bitmap keeps its cached rings");
}
