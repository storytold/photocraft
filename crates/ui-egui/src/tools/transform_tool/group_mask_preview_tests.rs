//! #27058: the masks of the groups around a transformed layer stay in place while its box is open.
//! Each case compares what the open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::vector::{Path, Subpath};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, LayerMask, VectorMask};
use photocraft_geom::Rect;
use photocraft_geom::warp::{BezierMesh, Warp};
use serde_json::json;

use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::warp::set_warp;
use crate::tools::transform_tool::{commit, follow_edits, leave_warp, navigator_shapes, styled_composite};

const KINDS: [&str; 4] = ["pixels", "type", "shape", "smart object"];

/// A 200 × 160 px document on a white Background with a layer of `kind` over 30,40-90,100 or about
/// there, selected.
fn document(kind: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.sync_views();
    match kind {
        "type" => drop(app.run("type.create", json!({"x": 25, "y": 110, "text": "HH", "size": 90, "color": "#0000ff"})).unwrap()),
        "shape" => drop(app.run("shape.create", json!({"kind": "rect", "rect": [30, 40, 60, 60], "fill": "#0000ff"})).unwrap()),
        _ => {
            add(&mut app, pixels("blue", Rect::new(30, 40, 90, 100), [0.0, 0.0, 1.0, 1.0]));
            if kind == "smart object" {
                app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            }
        }
    }
    let id = app.session.active().unwrap().active_layer.unwrap();
    (app, id)
}

fn pixels(name: &str, rect: Rect, colour: [f32; 4]) -> Layer {
    let mut l = Layer::raster(name, photocraft_color::PixelFormat::RGBA8);
    l.surface_mut().unwrap().fill_rect(rect, &colour);
    l
}

/// Adds `layer` on top of the document and selects it.
fn add(app: &mut PhotocraftApp, layer: Layer) {
    let id = layer.id;
    edit(app, |doc| doc.layers.push(layer));
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
}

fn edit(app: &mut PhotocraftApp, change: impl FnOnce(&mut Document)) {
    app.session
        .edit("edit", |doc: &mut Document, _| {
            change(doc);
            Ok(())
        })
        .unwrap();
}

/// Puts the top layer in a group with an orange layer under it, over x 60-140, and gives the group
/// its masks with `mask`.
fn group(app: &mut PhotocraftApp, mask: impl FnOnce(&mut Layer)) -> LayerId {
    let mut id = None;
    edit(app, |doc| {
        let layer = doc.layers.pop().unwrap();
        let mut group = Layer::group("group", vec![pixels("orange", Rect::new(60, 20, 140, 60), [1.0, 0.6, 0.2, 1.0]), layer]);
        mask(&mut group);
        id = Some(group.id);
        doc.layers.push(group);
    });
    id.unwrap()
}

/// A mask hiding `rect`.
fn hiding(rect: Rect) -> LayerMask {
    let mut mask = LayerMask::reveal_all();
    mask.surface.fill_rect(rect, &[0.0]);
    mask
}

/// Compares what the open box shows at `zoom` with the committed document, at every fourth pixel
/// whose surroundings are one colour there: edges are resampled differently.
fn compare(app: &mut PhotocraftApp, zoom: f32, case: &str) {
    let points: Vec<(i32, i32)> = (6..194).step_by(4).flat_map(|x| (6..154).step_by(4).map(move |y| (x, y))).collect();
    let shown = preview_points(app, zoom, &points);
    commit(app);
    assert!(app.ui.transform.is_none(), "{case}: {}", app.ui.status);
    let doc = app.session.active().unwrap().doc.clone();
    let mut compared = 0;
    for ((x, y), p) in points.into_iter().zip(shown) {
        let around = photocraft_compose::render(&doc, Rect::new(x - 3, y - 3, x + 4, y + 4));
        if !around.px.iter().all(|p| p.iter().zip(&around.px[0]).all(|(a, b)| (a - b).abs() < 1e-3)) {
            continue;
        }
        let committed = document_at(app, x, y);
        assert!(p.iter().zip(committed).all(|(a, b)| a.abs_diff(b) <= 2), "{case} at {x},{y}, zoom {zoom}: preview {p:?}, committed {committed:?}");
        compared += 1;
    }
    assert!(compared > 800, "{case}: compared {compared} points");
}

/// The group's mask hides the part of the layer that the box moves behind it, for each kind of layer.
#[test]
fn a_groups_mask_stays_in_place() {
    for kind in KINDS {
        for zoom in [1.0, 0.5] {
            let (mut app, _) = document(kind);
            group(&mut app, |g| g.mask = Some(hiding(Rect::new(100, 0, 200, 160))));
            open_box(&mut app);
            move_box(&mut app, 40.0, 10.0);
            compare(&mut app, zoom, kind);
        }
    }
}

/// So do the masks of groups inside groups and a vector mask, over a layer with an effect as well.
#[test]
fn nested_groups_and_a_vector_mask_hide_a_styled_layer() {
    for kind in KINDS {
        for styled in [false, true] {
            let (mut app, _) = document(kind);
            if styled {
                app.run("layer.layerStyle.stroke", json!({"size": 8, "color": "#ff0000", "position": "outside"})).unwrap();
            }
            group(&mut app, |g| {
                let path = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (110.0, 0.0), (110.0, 160.0), (0.0, 160.0)])]);
                g.vector_mask = Some(VectorMask { path, enabled: true, linked: true, density: 1.0, feather: 0.0 });
            });
            group(&mut app, |g| g.mask = Some(hiding(Rect::new(0, 90, 200, 160))));
            open_box(&mut app);
            move_box(&mut app, 40.0, 10.0);
            compare(&mut app, 1.0, &format!("{kind}, styled: {styled}"));
        }
    }
}

/// The effects of a masked group follow what its mask leaves of the moving layer: a stroke runs
/// along the mask's edge, where the finished pixels clipped by the mask would have none. A mask that
/// reveals everything leaves the stroke around the whole layer.
#[test]
fn a_masked_groups_own_effects_follow_the_mask() {
    for kind in KINDS {
        for (moved, hidden_from) in [(0.0, Some(60)), (40.0, Some(100)), (40.0, None)] {
            let (mut app, id) = document(kind);
            let mask = hidden_from.map_or_else(LayerMask::reveal_all, |x| hiding(Rect::new(x, 0, 200, 160)));
            let around = group(&mut app, |g| g.mask = Some(mask));
            app.session.execute("layer.select", json!({ "layer": around.0 })).unwrap();
            app.run("layer.layerStyle.stroke", json!({"size": 12, "color": "#ff0000", "position": "outside"})).unwrap();
            app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
            open_box(&mut app);
            move_box(&mut app, moved, 0.0);
            compare(&mut app, 1.0, &format!("{kind}, moved by {moved}, hidden from {hidden_from:?}"));
        }
    }
}

/// A paragraph's letters that hang out of its text box stay whole in a masked group with effects.
#[test]
fn letters_outside_the_text_box_show_in_a_styled_masked_group() {
    let (mut app, _) = document("pixels");
    app.run("type.create", json!({"text": "gjpqy", "size": 60, "box": [10, 10, 180, 48]})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    let around = group(&mut app, |g| g.mask = Some(hiding(Rect::new(190, 0, 200, 160))));
    app.session.execute("layer.select", json!({ "layer": around.0 })).unwrap();
    app.run("layer.layerStyle.colorOverlay", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
    open_box(&mut app);
    let bottom = app.ui.transform.as_ref().unwrap().rect_array()[3] as i32;
    move_box(&mut app, 0.0, 40.0);
    // The box ends just under the baseline. Under it, moved, and what the style's area adds around it.
    let points: Vec<(i32, i32)> = (bottom + 43..bottom + 56).flat_map(|y| (2..198).map(move |x| (x, y))).collect();
    let shown = preview_points(&app, 1.0, &points);
    commit(&mut app);
    let mut ink = 0;
    for ((x, y), p) in points.into_iter().zip(shown) {
        let committed = document_at(&app, x, y);
        if committed[0] > 250 && committed[1] < 5 {
            assert!(p[0] > 250 && p[1] < 5, "at {x},{y}: preview {p:?}, committed {committed:?}");
            ink += 1;
        }
    }
    assert!(ink > 20, "the letters hang out of the box: {ink} pixels under it");
}

/// A filtered Smart Object shown in a moving group while the box is open is drawn without its filters,
/// also when the group is composited for the effects of the masked group around it.
#[test]
fn a_smart_object_shown_in_a_styled_masked_group_has_no_filters() {
    let (mut app, id) = document("smart object");
    app.session.execute("filter.blur.gaussianBlur", json!({"radius": 6.0})).unwrap();
    let inner = group(&mut app, |_| {});
    let outer = group(&mut app, |g| g.mask = Some(hiding(Rect::new(150, 0, 200, 160))));
    app.session.execute("layer.select", json!({ "layer": outer.0 })).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#ff0000", "position": "outside"})).unwrap();
    app.session.execute("layer.select", json!({ "layer": inner.0 })).unwrap();
    edit(&mut app, |doc| doc.layer_mut(id).unwrap().visible = false);
    open_box(&mut app);
    edit(&mut app, |doc| doc.layer_mut(id).unwrap().visible = true);
    follow_edits(&mut app);
    let shown = preview_points(&app, 1.0, &[(31, 85)]);
    let blurred = document_at(&app, 31, 85);
    assert!(shown[0][2] > 250 && shown[0][0] < 5, "the object's edge is sharp: {shown:?}");
    assert!(blurred[0] > 20, "the document's is blurred: {blurred:?}");
}

/// A mask that is off hides nothing; switched on while the box is open, it hides again.
#[test]
fn a_disabled_mask_hides_nothing_until_it_is_switched_on() {
    for kind in KINDS {
        for switched_on in [false, true] {
            let (mut app, _) = document(kind);
            let id = group(&mut app, |g| g.mask = Some(LayerMask { enabled: false, ..hiding(Rect::new(100, 0, 200, 160)) }));
            open_box(&mut app);
            move_box(&mut app, 40.0, 10.0);
            if switched_on {
                edit(&mut app, |doc| doc.layer_mut(id).unwrap().mask.as_mut().unwrap().enabled = true);
                follow_edits(&mut app);
            }
            assert_eq!(styled_composite(&app, 1.0).is_some(), switched_on, "{kind}");
            compare(&mut app, 1.0, &format!("{kind}, switched on: {switched_on}"));
        }
    }
}

/// A mask given to the group while the box is open hides the moving layer at once, also its selected part.
#[test]
fn a_mask_added_under_the_open_box_hides_the_layer() {
    for kind in ["pixels", "type", "shape", "smart object", "selection"] {
        let (mut app, _) = document(if kind == "selection" { "pixels" } else { kind });
        let id = group(&mut app, |g| {
            if let LayerContent::Group(g) = &mut g.content {
                // The preview leaves out the text gamma, which a half-transparent type layer shows.
                g.children.last_mut().unwrap().opacity = if kind == "type" { 1.0 } else { 0.5 };
            }
        });
        if kind == "selection" {
            app.run("select.rect", json!({"x": 50, "y": 50, "width": 40, "height": 40})).unwrap();
        }
        open_box(&mut app);
        move_box(&mut app, 40.0, 10.0);
        edit(&mut app, |doc| doc.layer_mut(id).unwrap().mask = Some(hiding(Rect::new(100, 0, 200, 160))));
        follow_edits(&mut app);
        compare(&mut app, 1.0, kind);
    }
}

/// A flattened layer's texels hold neither its opacity nor its fill, which the box lays on once: in the
/// plain box, and in the composite a group mask turns on, also one given while the box is in Warp.
#[test]
fn a_half_opaque_layer_is_faded_once() {
    for kind in ["shape", "smart object"] {
        for (mask, warp) in [(false, false), (true, false), (true, true)] {
            let (mut app, id) = document(kind);
            edit(&mut app, |doc| {
                let layer = doc.layer_mut(id).unwrap();
                (layer.opacity, layer.fill_opacity) = (0.5, 0.8);
            });
            let around = group(&mut app, |_| {});
            open_box(&mut app);
            if warp {
                let ctx = app.ctx().clone();
                crate::tools::transform_tool::enter_warp(&mut app, &ctx).unwrap();
            }
            if mask {
                edit(&mut app, |doc| doc.layer_mut(around).unwrap().mask = Some(hiding(Rect::new(100, 0, 200, 160))));
                follow_edits(&mut app);
            }
            if warp {
                leave_warp(&mut app);
            }
            move_box(&mut app, 40.0, 10.0);
            compare(&mut app, 1.0, &format!("{kind}, mask: {mask}, warp: {warp}"));
        }
    }
}

/// A style given to the layer while the box is open, before its group gets a mask, is drawn once.
#[test]
fn a_style_added_before_the_group_mask_is_drawn_once() {
    for kind in KINDS {
        let (mut app, _) = document(kind);
        let around = group(&mut app, |_| {});
        open_box(&mut app);
        app.run("layer.layerStyle.stroke", json!({"size": 8, "color": "#ff0000", "position": "outside"})).unwrap();
        follow_edits(&mut app);
        edit(&mut app, |doc| doc.layer_mut(around).unwrap().mask = Some(hiding(Rect::new(100, 0, 200, 160))));
        follow_edits(&mut app);
        move_box(&mut app, 40.0, 10.0);
        compare(&mut app, 1.0, kind);
    }
}

/// A group mask that reveals everything costs no composite.
#[test]
fn a_reveal_all_group_mask_leaves_the_plain_preview() {
    let (mut app, _) = document("pixels");
    group(&mut app, |g| g.mask = Some(LayerMask::reveal_all()));
    open_box(&mut app);
    move_box(&mut app, 40.0, 10.0);
    assert!(styled_composite(&app, 1.0).is_none());
    compare(&mut app, 1.0, "reveal all");
}

/// The selected part of a pixel layer goes behind the group's mask too.
#[test]
fn a_groups_mask_hides_a_moved_selection() {
    let (mut app, _) = document("pixels");
    group(&mut app, |g| g.mask = Some(hiding(Rect::new(100, 0, 200, 160))));
    app.run("select.rect", json!({"x": 50, "y": 50, "width": 40, "height": 40})).unwrap();
    open_box(&mut app);
    move_box(&mut app, 40.0, 20.0);
    compare(&mut app, 1.0, "selection");
}

/// A clipping group in a masked group: its moving base, and a moving layer clipped to a base that stays.
#[test]
fn a_groups_mask_hides_a_clipping_group() {
    for kind in ["pixels", "shape"] {
        for base_moves in [true, false] {
            let (mut app, id) = document(kind);
            edit(&mut app, |doc| {
                let layer = doc.layers.pop().unwrap();
                let green = pixels("green", Rect::new(20, 30, 170, 80), [0.0, 0.8, 0.2, 1.0]);
                let (base, mut clipped) = if base_moves { (layer, green) } else { (green, layer) };
                clipped.clipped = true;
                let mut group = Layer::group("group", vec![base, clipped]);
                group.mask = Some(hiding(Rect::new(100, 0, 200, 160)));
                doc.layers.push(group);
            });
            app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
            open_box(&mut app);
            move_box(&mut app, 40.0, 10.0);
            compare(&mut app, 1.0, &format!("{kind}, base moves: {base_moves}"));
        }
    }
}

/// Warp mode draws the texels without a composite: a type or shape layer's carry the mask there, and
/// leaving it brings the box's composite back.
#[test]
fn warp_mode_keeps_the_mask_in_a_flattened_layers_texels() {
    let (mut app, _) = document("shape");
    group(&mut app, |g| g.mask = Some(hiding(Rect::new(60, 0, 200, 160))));
    open_box(&mut app);
    let opaque = |app: &PhotocraftApp| {
        let (image, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap();
        image.pixels.iter().filter(|p| p.a() == 255).count()
    };
    let whole = opaque(&app);
    let ctx = app.ctx().clone();
    crate::tools::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    let masked = opaque(&app);
    assert!(masked > 0 && masked < whole, "{masked} of {whole} texels show");
    leave_warp(&mut app);
    assert_eq!(opaque(&app), whole);
    move_box(&mut app, 20.0, 10.0);
    compare(&mut app, 1.0, "after Warp");
}

/// Under a layer that blends with it, a warped layer is composited in its group: the group's mask hides it
/// there and is not in its texels as well, also when the blend mode is set in Warp.
#[test]
fn a_groups_mask_applies_once_to_a_warped_layer_under_a_blended_one() {
    for kind in ["pixels", "shape", "smart object"] {
        for set_in_warp in [false, true] {
            let (mut app, id) = document(kind);
            group(&mut app, |g| g.mask = Some(hiding(Rect::new(60, 0, 200, 160))));
            let mut band = pixels("band", Rect::new(0, 60, 200, 80), [0.2, 0.9, 0.4, 1.0]);
            let above = band.id;
            band.blend = if set_in_warp { BlendMode::Normal } else { BlendMode::Multiply };
            add(&mut app, band);
            app.session.execute("layer.select", json!({ "layer": id.0 })).unwrap();
            open_box(&mut app);
            let ctx = app.ctx().clone();
            crate::tools::transform_tool::enter_warp(&mut app, &ctx).unwrap();
            if set_in_warp {
                edit(&mut app, |doc| doc.layer_mut(above).unwrap().blend = BlendMode::Multiply);
                follow_edits(&mut app);
            }
            // To the left: what the mask hid before the warp shows.
            let b = app.ui.transform.as_ref().unwrap().rect_array();
            set_warp(&mut app, Warp::custom(BezierMesh::identity(b, 1, 1).map_points(|[x, y]| [x - 24.0, y]), b));
            compare(&mut app, 1.0, &format!("{kind}, blend mode set in Warp: {set_in_warp}"));
        }
    }
}

/// The Navigator draws the masked composite in place of the bare pixels, at its own scale.
#[test]
fn the_navigator_draws_the_masked_layer() {
    let (mut app, _) = document("pixels");
    group(&mut app, |g| g.mask = Some(hiding(Rect::new(100, 0, 200, 160))));
    open_box(&mut app);
    move_box(&mut app, 40.0, 10.0);
    let ctx = app.ctx().clone();
    navigator_shapes(&app, &ctx, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 160.0)));
    let kept = app.transform_preview.as_ref().unwrap().navigator_styled.get().map(|p| p.builds());
    assert_eq!(kept, Some(1), "composited for the Navigator");
}

/// Resizing the box around its top-left corner by `(sx, sy)`, as dragging a corner handle does.
fn scale_box(app: &mut PhotocraftApp, sx: f64, sy: f64) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| {
        let origin = b.quad[0];
        for p in &mut b.quad {
            p.x = origin.x + (p.x - origin.x) * sx;
            p.y = origin.y + (p.y - origin.y) * sy;
        }
    });
}

/// #36025: resizing an alpha-masked layer (linked or unlinked) inside an alpha-masked group keeps
/// both masks accurate against the committed result, including at reduced zoom and partial opacity.
#[test]
fn masked_layer_inside_masked_group_matches_commit_when_resized() {
    for linked in [true, false] {
        for zoom in [1.0, 0.5] {
            let (mut app, id) = document("pixels");
            edit(&mut app, |doc| {
                let layer = doc.layer_mut(id).unwrap();
                layer.opacity = 0.75;
                let mut inner = hiding(Rect::new(30, 40, 55, 100));
                inner.linked = linked;
                layer.mask = Some(inner);
            });
            group(&mut app, |g| g.mask = Some(hiding(Rect::new(110, 0, 200, 160))));
            open_box(&mut app);
            scale_box(&mut app, 1.8, 1.4);
            compare(&mut app, zoom, &format!("linked: {linked}, zoom: {zoom}"));
        }
    }
}

/// #36025: on wgpu, resizing an alpha-masked layer inside an alpha-masked group uses the GPU
/// stationary-mask fast path without rebuilding the CPU styled preview or re-uploading the group
/// mask on every drag frame, and invalidates the cached mask when the group mask changes.
#[test]
fn gpu_masked_group_preview_reuses_cached_textures_while_resizing() {
    let _gpu = photocraft_testkit::gpu_lock();
    let require_gpu = std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some();
    let renderer = match std::panic::catch_unwind(egui_kittest::wgpu::WgpuTestRenderer::new) {
        Ok(r) => r,
        Err(error) if require_gpu => std::panic::resume_unwind(error),
        Err(_) => return,
    };
    let mut harness = egui_kittest::Harness::<Box<PhotocraftApp>>::builder()
        .with_size(egui::vec2(1100.0, 760.0))
        .with_pixels_per_point(1.0)
        .with_max_steps(32)
        .renderer(renderer)
        .build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                app.set_wgpu(rs.clone());
            }
            app
        });
    {
        let app = harness.state_mut();
        app.session.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
        app.sync_views();
        add(app, pixels("blue", Rect::new(30, 40, 90, 100), [0.0, 0.0, 1.0, 1.0]));
    }
    harness.run_steps(2);
    let _ = harness.render();
    if harness.state().gpu.is_none() {
        assert!(
            !require_gpu,
            "PHOTOCRAFT_REQUIRE_GPU_TESTS is set but app.gpu failed to initialize (fallback={:?}, fault={:?})",
            harness.state().perf.gpu_info.fallback,
            harness.state().gpu_fault,
        );
        return;
    }
    let id = harness.state().session.active().unwrap().active_layer.unwrap();
    edit(harness.state_mut(), |doc| {
        doc.layer_mut(id).unwrap().mask = Some(hiding(Rect::new(30, 40, 50, 100)));
    });
    let around = group(harness.state_mut(), |g| g.mask = Some(hiding(Rect::new(100, 0, 200, 160))));
    open_box(harness.state_mut());

    // Drag-resize across 6 distinct frames: the stationary mask must be uploaded only once and
    // the CPU StyledPreview must never build.
    for step in 1..=6 {
        let factor = 1.0 + 0.1 * f64::from(step);
        let prev = 1.0 + 0.1 * f64::from(step - 1);
        scale_box(harness.state_mut(), factor / prev, factor / prev);
        harness.step();
        let _ = harness.render().expect("render");
    }

    let styled_builds = harness.state().transform_preview.as_ref().and_then(|pv| pv.styled.as_ref()).map(|s| s.builds()).unwrap_or(0);
    assert_eq!(
        styled_builds,
        0,
        "GPU masked quad must bypass per-frame CPU StyledPreview builds (gpu={}, fault={:?})",
        harness.state().gpu.is_some(),
        harness.state().gpu_fault
    );

    let stats = |app: &PhotocraftApp| {
        let rs = app.gpu_render_state.as_ref()?;
        let renderer = rs.renderer.read();
        renderer.callback_resources.get::<super::super::gpu_mask::GpuMaskResources>().map(super::super::gpu_mask::GpuMaskResources::stats)
    };
    let (layer_uploads, mask_uploads, draws) = stats(harness.state()).unwrap_or((0, 0, 0));
    assert_eq!(mask_uploads, 1, "stationary group mask uploaded once across resize drag");
    assert!((1..=2).contains(&layer_uploads), "layer texture reused across resize drag: {layer_uploads}");
    assert!(draws >= 6, "GPU masked quad drew every resize frame: {draws}");

    // Editing the group mask while the box is open invalidates the cached stationary mask.
    edit(harness.state_mut(), |doc| doc.layer_mut(around).unwrap().mask = Some(hiding(Rect::new(80, 0, 200, 160))));
    follow_edits(harness.state_mut());
    harness.step();
    let _ = harness.render().expect("render");
    let (_, mask_uploads_after, _) = stats(harness.state()).unwrap_or((0, 0, 0));
    assert_eq!(mask_uploads_after, 2, "mask edit under open box re-uploads stationary mask");

    // Ending Free Transform must drop cached GPU textures so VRAM is not retained after exit.
    commit(harness.state_mut());
    assert!(harness.state().transform_preview.is_none());
    let empty = harness.state().gpu_render_state.as_ref().and_then(|rs| {
        rs.renderer.read().callback_resources.get::<super::super::gpu_mask::GpuMaskResources>().map(super::super::gpu_mask::GpuMaskResources::is_empty)
    });
    assert_eq!(empty, Some(true), "committing Free Transform must release cached GPU mask preview textures");
}

/// Regression: after a non-loss GPU fault triggers a GPU canvas rebuild (`set_wgpu`),
/// `GpuMaskResources` must not retain the old faulted `DeviceHealth`; the masked Free Transform
/// preview must rebuild its GPU resources, upload textures, and keep drawing.
#[test]
fn gpu_masked_group_preview_recovers_after_gpu_canvas_rebuild() {
    let _gpu = photocraft_testkit::gpu_lock();
    let require_gpu = std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some();
    let renderer = match std::panic::catch_unwind(egui_kittest::wgpu::WgpuTestRenderer::new) {
        Ok(r) => r,
        Err(error) if require_gpu => std::panic::resume_unwind(error),
        Err(_) => return,
    };
    let mut harness = egui_kittest::Harness::<Box<PhotocraftApp>>::builder()
        .with_size(egui::vec2(1100.0, 760.0))
        .with_pixels_per_point(1.0)
        .with_max_steps(32)
        .renderer(renderer)
        .build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                app.set_wgpu(rs.clone());
            }
            app
        });
    {
        let app = harness.state_mut();
        app.session.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
        app.sync_views();
        add(app, pixels("blue", Rect::new(30, 40, 90, 100), [0.0, 0.0, 1.0, 1.0]));
    }
    harness.run_steps(2);
    let _ = harness.render();
    if harness.state().gpu.is_none() {
        assert!(
            !require_gpu,
            "PHOTOCRAFT_REQUIRE_GPU_TESTS is set but app.gpu failed to initialize (fallback={:?}, fault={:?})",
            harness.state().perf.gpu_info.fallback,
            harness.state().gpu_fault,
        );
        return;
    }
    let id = harness.state().session.active().unwrap().active_layer.unwrap();
    edit(harness.state_mut(), |doc| {
        doc.layer_mut(id).unwrap().mask = Some(hiding(Rect::new(30, 40, 50, 100)));
    });
    group(harness.state_mut(), |g| g.mask = Some(hiding(Rect::new(100, 0, 200, 160))));
    open_box(harness.state_mut());
    scale_box(harness.state_mut(), 1.2, 1.2);
    harness.step();
    let _ = harness.render().expect("initial render");

    let mask_res_state = |app: &PhotocraftApp| {
        let rs = app.gpu_render_state.as_ref()?;
        let renderer = rs.renderer.read();
        let res = renderer.callback_resources.get::<super::super::gpu_mask::GpuMaskResources>()?;
        Some((res.stats(), res.is_ready()))
    };
    let ((layer_before, mask_before, draws_before), ready_before) = mask_res_state(harness.state()).expect("initial GpuMaskResources");
    assert!(ready_before && layer_before >= 1 && mask_before == 1 && draws_before >= 1);

    // Fault the first canvas's DeviceHealth with an OOM error so `check_gpu` rebuilds the GPU
    // canvas via `set_wgpu` with a fresh `DeviceHealth`.
    let old_health = harness.state().gpu_health().expect("gpu health");
    old_health.mark(photocraft_gpu::Fault::Error("Out of Memory".into()));
    assert!(!old_health.is_ok());

    scale_box(harness.state_mut(), 1.1, 1.1);
    harness.step();
    let _ = harness.render().expect("rebuild render");
    // Render one more frame after rebuild to confirm the new GPU mask resources upload and draw.
    scale_box(harness.state_mut(), 1.05, 1.05);
    harness.step();
    let _ = harness.render().expect("post-rebuild render");

    assert!(harness.state().gpu.is_some(), "GPU canvas must have rebuilt after OOM");
    assert!(harness.state().gpu_health().is_some_and(|h| h.is_ok()), "rebuilt GPU canvas must have fresh healthy DeviceHealth");
    let ((layer_after, mask_after, draws_after), ready_after) = mask_res_state(harness.state()).expect("rebuilt GpuMaskResources");
    assert!(ready_after, "GpuMaskResources must hold healthy DeviceHealth and valid bind group after rebuild");
    assert!(layer_after >= 1, "rebuilt GpuMaskResources must upload layer texture: {layer_after}");
    assert_eq!(mask_after, 1, "rebuilt GpuMaskResources must upload stationary mask once: {mask_after}");
    assert!(draws_after >= 1, "rebuilt GpuMaskResources must draw: {draws_after}");
    let styled_builds = harness.state().transform_preview.as_ref().and_then(|pv| pv.styled.as_ref()).map(|s| s.builds()).unwrap_or(0);
    assert_eq!(styled_builds, 0, "rebuilt GPU masked quad must stay off the CPU StyledPreview path");

    commit(harness.state_mut());
}
