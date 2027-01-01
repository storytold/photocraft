//! #28340: Free Transform previews a lone smart object the same way whatever Interpolation entry was last picked on a
//! pixel layer and whatever Preferences › General › Image Interpolation says. Pixel layers, and a pixel layer moved
//! together with a smart object, keep following the pick. A smart object's bar has no menu in any mode of the box nor
//! in the Warp phase (#28339), so a smart object there ignores the pick too.

use craft::draw::ui::transform::{Interpolation, TransformPhase};
use egui::{Pos2, TextureFilter};
use egui_kittest::Harness;
use photocraft_engine::prefs::Interpolation as Pref;
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Moving {
    Pixels,
    Smart,
    Both,
}

/// A 400 × 300 document at 100 % with a striped 200 × 150 layer: as pixels, as a smart object, or both selected.
fn harness(moving: Moving) -> AppHarness {
    harness_with(moving, 1.0, 8)
}

/// [`harness`] on a display of `ppp` device pixels per point.
fn harness_at(moving: Moving, ppp: f32) -> AppHarness {
    harness_with(moving, ppp, 8)
}

fn harness_with(moving: Moving, ppp: f32, depth: u8) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_pixels_per_point(ppp).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 300, "depth": depth})).unwrap();
        let pixels = striped(&mut app);
        if moving != Moving::Pixels {
            if moving == Moving::Both {
                striped(&mut app);
            }
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            if moving == Moving::Both {
                app.run("layer.select", json!({"layer": pixels, "mode": "add"})).unwrap();
            }
        }
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.actualPixels", json!({})).unwrap();
    h.run_steps(4);
    h
}

/// Adds a grey layer with black lines and returns its id.
fn striped(app: &mut PhotocraftApp) -> u64 {
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("stripes", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(100, 75, 300, 225), &[0.5, 0.5, 0.5, 1.0]);
            for x in (100..300).step_by(10) {
                surface.fill_rect(photocraft_geom::Rect::new(x, 75, x + 1, 225), &[0.0, 0.0, 0.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    app.session.active().unwrap().active_layer.unwrap().0
}

/// [`turned_in`] Free Transform.
fn turned(moving: Moving, pick: Option<Interpolation>, preference: Pref) -> AppHarness {
    turned_in("edit.freeTransform", moving, pick, preference)
}

/// Opens the box from `command` with `pick` last picked and `preference` set, and turns the box by 30°.
fn turned_in(command: &str, moving: Moving, pick: Option<Interpolation>, preference: Pref) -> AppHarness {
    turn(harness(moving), command, moving, pick, preference)
}

/// [`turned_in`] for the document `h` holds.
fn turn(mut h: AppHarness, command: &str, moving: Moving, pick: Option<Interpolation>, preference: Pref) -> AppHarness {
    h.state_mut().ui.tool_options.transform.interpolation = pick;
    h.state_mut().session.edit_prefs(|p| p.general.image_interpolation = preference);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
    let t = h.state_mut().ui.transform.as_mut().expect("an open box");
    assert_eq!(t.layers.len(), if moving == Moving::Both { 2 } else { 0 }, "{moving:?}: the box holds what the case names");
    t.edit_box(|b| *b = b.turned_about_pivot(30.0_f64.to_radians()));
    h.run_steps(4);
    h
}

/// A mesh as drawn: its corners, its uv and the filter of its texture.
type Drawn = (Vec<(Pos2, Pos2)>, TextureFilter);

fn drawn(ctx: &egui::Context, mesh: &egui::Mesh) -> Option<Drawn> {
    let filter = ctx.tex_manager().read().meta(mesh.texture_id)?.options.magnification;
    Some((mesh.vertices.iter().map(|v| (v.pos, v.uv)).collect(), filter))
}

fn meshes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Mesh>) {
    match shape {
        egui::Shape::Mesh(mesh) => out.push(mesh),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| meshes(s, out)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|s| meshes(&s.shape, out)),
        _ => {}
    }
}

/// The moving pixels on the canvas at `zoom`: the one textured mesh whose sides are turned with the box.
fn on_canvas_at(h: &AppHarness, zoom: f32) -> Drawn {
    let mut all = Vec::new();
    h.output().shapes.iter().for_each(|c| meshes(&c.shape, &mut all));
    let turned = |m: &&egui::Mesh| {
        let bounds = m.calc_bounds();
        bounds.center().x < 1100.0
            && bounds.width() > 200.0 * zoom
            && m.vertices.iter().any(|v| v.pos.x == bounds.left() && v.pos.y > bounds.top() + 20.0 * zoom && v.pos.y < bounds.bottom() - 20.0 * zoom)
    };
    let found: Vec<Drawn> = all.into_iter().filter(turned).filter_map(|m| drawn(&h.ctx, m)).collect();
    assert_eq!(found.len(), 1, "one mesh of moving pixels: {found:?}");
    found.into_iter().next().unwrap()
}

/// The moving pixels on the canvas: the one textured mesh whose sides are turned with the box.
fn on_canvas(h: &AppHarness) -> Drawn {
    on_canvas_at(h, 1.0)
}

/// The moving pixels as the Navigator draws them at `size`.
fn in_navigator_sized(h: &AppHarness, size: egui::Vec2) -> Drawn {
    let view = egui::Rect::from_min_size(Pos2::ZERO, size);
    let shapes = crate::transform_tool::navigator_shapes(h.state(), &h.ctx, view);
    let mut all = Vec::new();
    shapes.iter().for_each(|s| meshes(s, &mut all));
    drawn(&h.ctx, all.first().expect("the Navigator draws the moving pixels")).expect("their texture")
}

/// The moving pixels as the Navigator draws them.
fn in_navigator(h: &AppHarness) -> Drawn {
    in_navigator_sized(h, egui::vec2(400.0, 300.0))
}

/// Sets the canvas view's zoom and runs a few steps so the preview draws at that zoom.
fn set_zoom(h: &mut AppHarness, zoom: f32) {
    h.state_mut().ui.views[0].zoom = zoom;
    h.state_mut().ui.views[0].zoom_from = None;
    h.state_mut().ui.views[0].clear_pending();
    h.run_steps(4);
}

#[test]
fn a_smart_objects_preview_is_the_same_for_every_pick_and_preference() {
    let mut shown = Vec::new();
    for pick in [None, Some(Interpolation::NearestNeighbor), Some(Interpolation::Bilinear)] {
        for preference in [Pref::Nearest, Pref::BicubicAutomatic] {
            let h = turned(Moving::Smart, pick, preference);
            shown.push((format!("{pick:?} picked, {preference:?} preferred"), on_canvas(&h), in_navigator(&h)));
        }
    }
    let (_, canvas, navigator) = &shown[0];
    for (case, c, n) in &shown[1..] {
        assert_eq!(c, canvas, "canvas, {case}");
        assert_eq!(n, navigator, "Navigator, {case}");
    }
}

#[test]
fn pixel_layers_and_mixed_boxes_keep_following_the_pick() {
    for moving in [Moving::Pixels, Moving::Both] {
        for (pick, filter) in [(Interpolation::NearestNeighbor, TextureFilter::Nearest), (Interpolation::Bilinear, TextureFilter::Linear)] {
            let h = turned(moving, Some(pick), Pref::BicubicAutomatic);
            assert_eq!(on_canvas(&h).1, filter, "canvas, {moving:?}, {pick:?}");
            assert_eq!(in_navigator(&h).1, filter, "Navigator, {moving:?}, {pick:?}");
        }
    }
}

#[test]
fn a_smart_object_in_the_warp_phase_ignores_the_pick_its_bar_hides() {
    let mut filters = Vec::new();
    for pick in [Interpolation::NearestNeighbor, Interpolation::Bilinear] {
        let mut h = turned_in("edit.transform.scale", Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
        h.run_steps(4);
        let t = h.state().ui.transform.as_ref().expect("an open box");
        assert_eq!(t.session.phase(), TransformPhase::Warp, "{pick:?}: the box is in Warp");
        filters.push(in_navigator(&h).1);
    }
    assert_eq!(filters, [TextureFilter::Linear; 2], "Navigator, Nearest Neighbor then Bilinear picked");
}

#[test]
fn a_smart_object_in_skew_distort_and_perspective_ignores_the_pick_too() {
    for command in ["edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"] {
        let [nearest, bilinear] = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
            let h = turned_in(command, Moving::Smart, Some(pick), Pref::BicubicAutomatic);
            (on_canvas(&h), in_navigator(&h))
        });
        assert_eq!(nearest, bilinear, "{command}");
    }
}

#[test]
fn a_smart_object_in_scale_follows_the_menu_its_bar_shows() {
    for command in ["edit.transform.scale", "edit.transform.rotate"] {
        let [nearest, bilinear] = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
            let h = turned_in(command, Moving::Smart, Some(pick), Pref::BicubicAutomatic);
            (on_canvas(&h), in_navigator(&h))
        });
        let (canvas, navigator) = &nearest;
        assert_eq!(canvas.1, TextureFilter::Linear, "canvas, {command} at 100 %");
        assert_eq!(navigator.1, TextureFilter::Linear, "Navigator, {command} at 100 %");
        assert_eq!(nearest.0, bilinear.0, "canvas, {command}");
        assert_eq!(nearest.1, bilinear.1, "Navigator, {command}");
    }
}

#[test]
fn a_smart_object_under_a_blending_layer_ignores_the_pick_too() {
    let composites = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
        let mut h = harness(Moving::Smart);
        let app = h.state_mut();
        let smart = app.session.active().unwrap().active_layer.unwrap().0;
        let over = striped(app);
        app.session
            .edit("blend", |doc, _| {
                doc.layer_mut(photocraft_doc::LayerId(over)).unwrap().blend = photocraft_color::BlendMode::Multiply;
                Ok(())
            })
            .unwrap();
        app.run("layer.select", json!({"layer": smart})).unwrap();
        let h = turn(h, "edit.freeTransform", Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("composited in its place").0
    });
    assert!(composites[0] == composites[1], "the composite follows the hidden pick");
}

#[test]
fn a_smart_object_in_a_styled_masked_group_ignores_the_pick_too() {
    let composites = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
        let mut h = harness(Moving::Smart);
        let app = h.state_mut();
        let smart = app.session.active().unwrap().active_layer.unwrap();
        let mut group = None;
        app.session
            .edit("group", |doc, _| {
                let layer = doc.layers.pop().unwrap();
                let around = photocraft_doc::Layer::group("group", vec![layer]);
                group = Some(around.id);
                doc.layers.push(photocraft_doc::Layer { mask: Some(photocraft_doc::LayerMask::reveal_all()), ..around });
                Ok(())
            })
            .unwrap();
        app.run("layer.select", json!({"layer": group.unwrap().0})).unwrap();
        app.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#ff0000", "position": "outside"})).unwrap();
        app.run("layer.select", json!({"layer": smart.0})).unwrap();
        let h = turn(h, "edit.freeTransform", Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("composited in its place").0
    });
    assert!(composites[0] == composites[1], "the composite follows the hidden pick");
}

#[test]
fn a_smart_object_at_100_and_200_percent_previews_hard_edges_for_every_pick_and_preference() {
    for zoom in [1.0, 2.0] {
        for pick in [None, Some(Interpolation::NearestNeighbor), Some(Interpolation::Bilinear)] {
            for preference in [Pref::Nearest, Pref::BicubicAutomatic] {
                let mut h = turned(Moving::Smart, pick, preference);
                set_zoom(&mut h, zoom);
                assert_eq!(on_canvas_at(&h, zoom).1, TextureFilter::Nearest, "canvas at {zoom}x, {pick:?}, {preference:?}");
                assert_eq!(in_navigator_sized(&h, egui::vec2(200.0, 150.0)).1, TextureFilter::Linear, "zoomed-out Navigator at {zoom}x");
            }
        }
    }
}

#[test]
fn a_smart_object_between_100_and_200_percent_keeps_linear_preview() {
    let mut h = turned(Moving::Smart, Some(Interpolation::NearestNeighbor), Pref::Nearest);
    set_zoom(&mut h, 1.5);
    assert_eq!(on_canvas_at(&h, 1.5).1, TextureFilter::Linear, "canvas at 150 %");
    assert_eq!(in_navigator_sized(&h, egui::vec2(600.0, 450.0)).1, TextureFilter::Linear, "Navigator at 150 %");
}

#[test]
fn a_smart_object_below_100_percent_previews_smoothly_including_under_a_blending_layer() {
    let zoom_out = 2.0 / 3.0;
    for pick in [Interpolation::NearestNeighbor, Interpolation::Bilinear] {
        let mut h = turned(Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        set_zoom(&mut h, zoom_out);
        assert_eq!(on_canvas_at(&h, zoom_out).1, TextureFilter::Linear, "canvas at 66.67 %, {pick:?}");
    }

    let mut h = harness(Moving::Smart);
    let app = h.state_mut();
    let smart = app.session.active().unwrap().active_layer.unwrap().0;
    let over = striped(app);
    app.session
        .edit("blend", |doc, _| {
            doc.layer_mut(photocraft_doc::LayerId(over)).unwrap().blend = photocraft_color::BlendMode::Multiply;
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": smart})).unwrap();
    let h = turn(h, "edit.freeTransform", Moving::Smart, Some(Interpolation::Bilinear), Pref::BicubicAutomatic);

    let distinct_shades =
        |img: &egui::ColorImage| -> usize { img.pixels.iter().map(|p| [p.r(), p.g(), p.b()]).collect::<std::collections::HashSet<_>>().len() };
    let (at_100, _) = crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("100 % composite");
    let shades_100 = distinct_shades(&at_100);
    assert!(shades_100 <= 4, "100 % composite under Multiply should keep hard edges, got {shades_100} shades");

    let (at_67, _) = crate::tools::transform_tool::styled_composite(h.state(), zoom_out).expect("66.67 % composite");
    let shades_67 = distinct_shades(&at_67);
    assert!(shades_67 > shades_100 * 2, "66.67 % composite under Multiply should smooth edges: {shades_67} vs {shades_100}");
}

#[test]
fn a_16_or_32_bit_smart_object_keeps_linear_preview_at_100_percent() {
    for depth in [16, 32] {
        let h = turn(harness_with(Moving::Smart, 1.0, depth), "edit.freeTransform", Moving::Smart, Some(Interpolation::NearestNeighbor), Pref::Nearest);
        assert_eq!(on_canvas(&h).1, TextureFilter::Linear, "{depth}-bit document at 100 % keeps Linear preview");
    }
}

#[test]
fn a_smart_object_in_skew_distort_and_perspective_at_100_percent_previews_hard_edges() {
    for command in ["edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"] {
        let h = turned_in(command, Moving::Smart, Some(Interpolation::Bilinear), Pref::BicubicAutomatic);
        assert_eq!(on_canvas(&h).1, TextureFilter::Nearest, "{command} at 100 %");
    }
}

#[test]
fn a_smart_object_at_100_percent_on_a_fractional_display_scale_previews_hard_edges() {
    for ppp in [1.25, 1.7, 2.5] {
        let h = turn(harness_at(Moving::Smart, ppp), "edit.freeTransform", Moving::Smart, None, Pref::BicubicAutomatic);
        assert_eq!(h.state().ui.views[0].zoom, 1.0, "{ppp} pixels per point: the view shows 100 %");
        assert_eq!(on_canvas_at(&h, 1.0 / ppp).1, TextureFilter::Nearest, "canvas at {ppp} pixels per point");
    }
}

/// The smart object turned by 30° and shrunk by `k` about its pivot.
fn shrunk(k: f64, command: &str) -> AppHarness {
    let mut h = turned_in(command, Moving::Smart, None, Pref::BicubicAutomatic);
    h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(k, k));
    h.run_steps(4);
    h
}

#[test]
fn a_smart_object_shrunk_to_a_quarter_keeps_its_mip_level_while_one_shrunk_to_half_is_hard() {
    for command in ["edit.freeTransform", "edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"] {
        let quarter = shrunk(0.25, command);
        assert_eq!(on_canvas_at(&quarter, 0.25).1, TextureFilter::Linear, "{command}: canvas at 25 % size");
        assert_eq!(in_navigator(&quarter).1, TextureFilter::Linear, "{command}: Navigator at 25 % size");
        let half = shrunk(0.5, command);
        assert_eq!(on_canvas_at(&half, 0.5).1, TextureFilter::Nearest, "{command}: canvas at 50 % size");
    }
}

#[test]
fn a_smart_object_shrunk_in_a_high_density_navigator_keeps_mip_filtering() {
    let mut h = turn(harness_at(Moving::Smart, 2.0), "edit.freeTransform", Moving::Smart, None, Pref::BicubicAutomatic);
    let size = egui::vec2(200.0, 150.0);
    assert_eq!(in_navigator_sized(&h, size).1, TextureFilter::Nearest, "unscaled at 100 % device zoom");
    h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(0.5, 0.5));
    h.run_steps(4);
    assert_eq!(in_navigator_sized(&h, size).1, TextureFilter::Linear, "reduced below the Navigator's mip threshold");
}

#[test]
fn a_smart_object_shrunk_to_a_quarter_under_a_blending_layer_keeps_the_detail_of_its_pattern() {
    let composite = |k: f64| {
        let mut h = harness(Moving::Smart);
        let app = h.state_mut();
        let smart = app.session.active().unwrap().active_layer.unwrap().0;
        let over = striped(app);
        app.session
            .edit("blend", |doc, _| {
                doc.layer_mut(photocraft_doc::LayerId(over)).unwrap().blend = photocraft_color::BlendMode::Multiply;
                Ok(())
            })
            .unwrap();
        app.run("layer.select", json!({"layer": smart})).unwrap();
        let mut h = turn(h, "edit.freeTransform", Moving::Smart, None, Pref::BicubicAutomatic);
        h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(k, k));
        h.run_steps(4);
        crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("composited in its place").0
    };
    let shades = |img: &egui::ColorImage| img.pixels.iter().map(|p| [p.r(), p.g(), p.b()]).collect::<std::collections::HashSet<_>>().len();
    let (half, quarter) = (shades(&composite(0.5)), shades(&composite(0.25)));
    assert!(quarter > half, "the averaged levels of the quarter keep more shades than the hard half: {quarter} vs {half}");
}

/// The smart object in Free Transform on a display of `ppp` device pixels per point, under a Multiply layer.
fn under_multiply(ppp: f32, pick: Option<Interpolation>) -> AppHarness {
    let mut h = harness_at(Moving::Smart, ppp);
    let app = h.state_mut();
    let smart = app.session.active().unwrap().active_layer.unwrap().0;
    let over = striped(app);
    app.session
        .edit("blend", |doc, _| {
            doc.layer_mut(photocraft_doc::LayerId(over)).unwrap().blend = photocraft_color::BlendMode::Multiply;
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": smart})).unwrap();
    turn(h, "edit.freeTransform", Moving::Smart, pick, Pref::BicubicAutomatic)
}

/// The smart object in Free Transform with a stroke around it.
fn stroked() -> AppHarness {
    let mut h = harness(Moving::Smart);
    h.state_mut().run("layer.layerStyle.stroke", json!({"size": 4, "color": "#ff0000", "position": "outside"})).unwrap();
    turn(h, "edit.freeTransform", Moving::Smart, None, Pref::BicubicAutomatic)
}

/// What the box of `h`, scaled by `k` about its pivot, composites at `zoom`.
fn composite_shrunk(mut h: AppHarness, k: f64, zoom: f32) -> egui::ColorImage {
    h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(k, k));
    h.run_steps(4);
    crate::tools::transform_tool::styled_composite(h.state(), zoom).expect("composited").0
}

#[test]
fn a_shrunk_smart_objects_composite_is_the_same_at_300_percent() {
    // A composite is sampled at the document's resolution however far the view is zoomed in.
    let multiplied = |zoom: f32| composite_shrunk(under_multiply(1.0, None), 0.25, zoom);
    assert!(multiplied(1.0) == multiplied(3.0), "under Multiply");
    assert!(composite_shrunk(stroked(), 0.25, 1.0) == composite_shrunk(stroked(), 0.25, 3.0), "with a stroke");
}

/// What the textures of the canvas's styled composites (the framework's store of them) are filtered by.
fn composite_filters(h: &AppHarness) -> Vec<(String, TextureFilter)> {
    let mut all = Vec::new();
    h.output().shapes.iter().for_each(|c| meshes(&c.shape, &mut all));
    let manager = h.ctx.tex_manager();
    let manager = manager.read();
    all.into_iter()
        .filter_map(|m| manager.meta(m.texture_id))
        .filter(|meta| meta.name.contains("craft_imaging.styled_preview"))
        .map(|meta| (meta.name.clone(), meta.options.magnification))
        .collect()
}

#[test]
fn the_composite_of_a_smart_object_under_a_blending_layer_is_hard_from_100_percent() {
    use TextureFilter::{Linear, Nearest};
    // At 1.7 pixels per point the framework's own zoom of a 200 % view falls just short of 2.
    for ppp in [1.0, 1.7] {
        for (k, zoom, filter) in
            [(1.0, 0.5, Linear), (1.0, 1.0, Nearest), (1.0, 1.5, Linear), (1.0, 2.0, Nearest), (0.25, 1.0, Nearest), (0.25, 1.5, Linear), (2.0, 1.0, Linear)]
        {
            let mut h = under_multiply(ppp, Some(Interpolation::Bilinear));
            h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(k, k));
            // The view's zoom is in screen pixels per document pixel, whatever the display's scale.
            set_zoom(&mut h, zoom);
            let shown = composite_filters(&h);
            assert!(!shown.is_empty() && shown.iter().all(|(_, f)| *f == filter), "{ppp} ppp, {k} size, {zoom}x: {shown:?}");
        }
    }
}

#[test]
fn an_enlarged_smart_object_keeps_linear_preview_at_100_and_200_percent() {
    for command in ["edit.freeTransform", "edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"] {
        for scale in [2.0, 3.0] {
            for zoom in [1.0, 2.0] {
                let mut h = turned_in(command, Moving::Smart, None, Pref::BicubicAutomatic);
                h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(scale, scale));
                set_zoom(&mut h, zoom);
                assert_eq!(on_canvas_at(&h, zoom).1, TextureFilter::Linear, "{command}: canvas scaled {scale}x at {zoom}x");
                assert_eq!(in_navigator(&h).1, TextureFilter::Linear, "{command}: Navigator scaled {scale}x at {zoom}x");
            }
        }
    }
}
