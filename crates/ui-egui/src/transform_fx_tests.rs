//! Free Transform previews a styled layer with its style (#3653), through the real session and
//! canvas: at every bit depth and colour mode, for pixel layers and groups, following edits made
//! while the box is open, and matching what the commit leaves.

use egui::ColorImage;
use photocraft_doc::{Layer, LayerId};
use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

use crate::PhotocraftApp;
use craft::imaging::ui::transform_preview::StylePlan;

/// A 200 × 160 document with a 40 × 20 blue block at (60, 60) on its own layer, wearing a 4 px
/// yellow outside Stroke (yellow stays apart from the blue in every mode, also as a Grayscale grey).
fn app(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": mode, "depth": depth})).unwrap();
    app.run("layer.new.layer", json!({"name": "styled"})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#ffff00", "position": "outside"})).unwrap();
    app.sync_views();
    app
}

fn begin(app: &mut PhotocraftApp) {
    let app_ctx = app.ctx().clone();
    crate::transform_tool::begin(app, &app_ctx).unwrap();
}

/// What the box draws for the styled layer at `zoom`: `None` when it draws the bare pixels.
fn composite(app: &PhotocraftApp, zoom: f32) -> Option<(ColorImage, StylePlan)> {
    crate::transform_tool::styled_composite(app, zoom)
}

/// The composite at a document point, as unmultiplied `[r, g, b, a]` in 0..=1. The image covers `plan.shown`, in work
/// pixels.
fn at(c: &(ColorImage, StylePlan), x: f64, y: f64) -> [f32; 4] {
    let (image, plan) = c;
    let px = (x * plan.scale).floor() as i32 - plan.shown.x0;
    let py = (y * plan.scale).floor() as i32 - plan.shown.y0;
    if px < 0 || py < 0 || px as usize >= image.size[0] || py as usize >= image.size[1] {
        return [0.0; 4];
    }
    image.pixels[py as usize * image.size[0] + px as usize].to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0)
}

fn set_quad(app: &mut PhotocraftApp, quad: [[f64; 2]; 4]) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| b.quad = quad.map(|[x, y]| (x, y).into()));
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn edit_layer(app: &mut PhotocraftApp, f: impl FnOnce(&mut Layer)) {
    let id = active(app);
    app.session
        .edit("edit", |doc, _| {
            f(doc.layer_mut(id).unwrap());
            Ok(())
        })
        .unwrap();
}

fn gradient_group_app(inside_artboard: bool, clipping_base: bool) -> Box<PhotocraftApp> {
    use photocraft_color::Color;
    use photocraft_doc::{Artboard, BlendMode, Effect, FxCommon, FxPaint, Gradient, LayerContent, StrokeFx, StrokePosition};
    use photocraft_geom::Rect;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 200, "background": "transparent"})).unwrap();
    let id = app
        .session
        .edit("setup", |doc, active| {
            let mut rectangle = Layer::raster("rectangle", doc.pixel_format());
            rectangle.surface_mut().unwrap().fill_rect(Rect::new(5, 170, 35, 190), &[1.0; 4]);
            let mut group = Layer::group("gradient group", vec![rectangle]);
            group.effects.items = vec![Effect::Stroke(StrokeFx {
                common: FxCommon::new(BlendMode::Normal, 1.0),
                size: 5.0,
                position: StrokePosition::Inside,
                paint: FxPaint::Gradient(Gradient {
                    stops: vec![(0.0, Color::BLACK), (1.0, Color::rgb(151.0 / 255.0, 36.0 / 255.0, 34.0 / 255.0))],
                    angle: 90.0,
                    align: true,
                    ..Gradient::default()
                }),
                overprint: false,
                fill: Default::default(),
            })];
            let id = group.id;
            let mut layers = vec![group];
            if clipping_base {
                let mut member = Layer::raster("clipped member", doc.pixel_format());
                member.surface_mut().unwrap().fill_rect(Rect::new(15, 178, 25, 182), &[0.0, 1.0, 0.0, 1.0]);
                member.clipped = true;
                layers.push(member);
            }
            if inside_artboard {
                let mut board = Layer::group("board", layers);
                if let LayerContent::Group(g) = &mut board.content {
                    g.artboard = Some(Artboard::new(doc.bounds()));
                }
                layers = vec![board];
            }
            doc.layers = layers.into();
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    app.sync_views();
    app
}

/// A group's gradient stroke keeps the canvas frame through the ordinary and clipping-group
/// styled preview paths, including reduced work pixels. An artboard group's frame stays local.
#[test]
fn group_gradient_stroke_preview_matches_commit_with_and_without_clipping() {
    use photocraft_geom::Rect;
    let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 0.03);
    for inside_artboard in [false, true] {
        for clipping_base in [false, true] {
            let mut app = gradient_group_app(inside_artboard, clipping_base);
            let original = app.session.active().unwrap().doc.clone();
            let before = photocraft_compose::render(&original, Rect::from_xywh(20, 170, 1, 1)).px[0];
            if !inside_artboard {
                assert!(before[0] < 0.2, "fixture: a plain group's stroke spans the canvas: {before:?}");
            }
            begin(&mut app);
            for zoom in [1.0, 0.5] {
                let c = composite(&app, zoom).expect("styled group preview");
                let source = |v: f64| (((v * c.1.scale).floor() + 0.5) / c.1.scale).floor() as i32;
                let expected = photocraft_compose::render(&original, Rect::from_xywh(source(20.0), source(170.0), 1, 1)).px[0];
                let preview = at(&c, 20.0, 170.0);
                assert!(close(preview, expected), "artboard={inside_artboard} clip={clipping_base} zoom={zoom}: {preview:?} vs {expected:?}");
                if clipping_base && zoom == 1.0 {
                    let member = at(&c, 20.0, 180.0);
                    assert!(member[1] > 0.9 && member[0] < 0.1, "the clipping-group preview includes its still member: {member:?}");
                }
            }
            // Moved up, then scaled to three times the height.
            for bottom in [100.0, 140.0] {
                let mut app = gradient_group_app(inside_artboard, clipping_base);
                begin(&mut app);
                set_quad(&mut app, [[5.0, 80.0], [35.0, 80.0], [35.0, bottom], [5.0, bottom]]);
                let c = composite(&app, 1.0).unwrap();
                crate::transform_tool::commit(&mut app);
                assert!(app.ui.transform.is_none());
                // Inside the stroke's top and bottom sides, off the edge rows the resampling softens.
                for y in [82, bottom as i32 - 3] {
                    let preview = at(&c, 20.0, f64::from(y));
                    let committed = photocraft_compose::render(&app.session.active().unwrap().doc, Rect::from_xywh(20, y, 1, 1)).px[0];
                    assert!(close(preview, committed), "artboard={inside_artboard} clip={clipping_base} bottom={bottom} y={y}: {preview:?} vs {committed:?}");
                }
            }
        }
    }
}

/// The effects compose document colours: a monitor change alters the shown texture (the preview cache's rule) but
/// never the composite the effects read.
#[test]
fn styled_texture_tracks_monitor_changes_without_recoloring_effect_inputs() {
    let mut app = app("rgb", 16);
    begin(&mut app);
    let raw = composite(&app, 1.0).unwrap().0;
    for monitor in ["srgb", "display-p3", "srgb"] {
        app.session.color_mut().settings.monitor_profile = monitor.into();
        crate::canvas::testing::frame(&mut app);
        assert_eq!(composite(&app, 1.0).unwrap().0.pixels, raw.pixels, "monitor={monitor}: effects still use document colors");
    }
}

#[test]
fn the_style_shows_while_the_box_is_open_at_every_depth_and_mode() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("gray", 16), ("cmyk", 8), ("cmyk", 16), ("lab", 8)] {
        let mut app = app(mode, depth);
        begin(&mut app);
        let c = composite(&app, 1.0).unwrap_or_else(|| panic!("{mode}/{depth}: styled"));
        let (fill, stroke) = (at(&c, 80.0, 70.0), at(&c, 57.0, 70.0));
        assert!(fill[3] > 0.99 && stroke[3] > 0.99, "{mode}/{depth}: {fill:?} {stroke:?}");
        assert!(fill.iter().zip(stroke).any(|(a, b)| (a - b).abs() > 0.1), "{mode}/{depth}: the stroke has its own colour: {fill:?} {stroke:?}");
        if mode == "rgb" {
            assert!(stroke[0] > 0.9 && stroke[2] < 0.1 && fill[2] > 0.9 && fill[0] < 0.1, "{depth}: {fill:?} {stroke:?}");
        }
        assert_eq!(at(&c, 53.0, 70.0)[3], 0.0, "{mode}/{depth}: nothing past the stroke");
        // Twice the size about the middle: the block is 40..120 × 50..90 and the stroke is
        // still 4 px, drawn round the new edge.
        set_quad(&mut app, [[40.0, 50.0], [120.0, 50.0], [120.0, 90.0], [40.0, 90.0]]);
        let c = composite(&app, 1.0).unwrap();
        assert!(at(&c, 80.0, 70.0)[3] > 0.99 && at(&c, 37.0, 70.0)[3] > 0.99 && at(&c, 122.0, 70.0)[3] > 0.99, "{mode}/{depth}");
        assert!(at(&c, 37.0, 70.0).iter().zip(stroke).all(|(a, b)| (a - b).abs() < 0.02), "{mode}/{depth}: the same stroke");
        assert_eq!(at(&c, 33.0, 70.0)[3], 0.0, "{mode}/{depth}: the stroke did not grow with the box");
        assert_eq!(at(&c, 126.0, 70.0)[3], 0.0, "{mode}/{depth}");
    }
}

/// The preview is the layer as the commit leaves it: same stroke, same shadow, same place.
#[test]
fn the_preview_matches_the_committed_layer() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8)] {
        let mut app = app(mode, depth);
        app.run("layer.layerStyle.dropShadow", json!({"distance": 9, "size": 4, "opacity": 80, "add": true})).unwrap();
        begin(&mut app);
        // One and a half times the size, turned 20° about the middle of the block (80, 70).
        let (sin, cos) = 20f64.to_radians().sin_cos();
        let quad = [[-30.0, -15.0], [30.0, -15.0], [30.0, 15.0], [-30.0, 15.0]].map(|[x, y]: [f64; 2]| [80.0 + x * cos - y * sin, 70.0 + x * sin + y * cos]);
        set_quad(&mut app, quad);
        let (shown, plan) = composite(&app, 1.0).unwrap();
        crate::transform_tool::commit(&mut app);
        assert!(app.ui.transform.is_none(), "{mode}/{depth}: committed");
        // The committed layer alone, over transparency.
        let st = app.session.active().unwrap();
        let mut solo = (*st.doc).clone();
        let id = st.active_layer.unwrap();
        for l in solo.layers.iter_mut() {
            l.visible = l.id == id;
        }
        let s = plan.shown;
        let committed = photocraft_compose::render(&solo, photocraft_geom::Rect::new(s.x0, s.y0, s.x1, s.y1));
        let premultiplied = |p: &[f32; 4]| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]];
        let (mut sum, mut off) = (0.0f64, 0usize);
        for (a, b) in shown.pixels.iter().zip(&committed.px) {
            let a = a.to_array().map(|v| f32::from(v) / 255.0);
            let d = a.iter().zip(premultiplied(b)).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
            sum += f64::from(d);
            off += usize::from(d > 0.25);
        }
        let n = shown.pixels.len();
        assert_eq!(n, committed.px.len(), "{mode}/{depth}: the preview covers what the commit renders");
        assert!(n > 4000, "{mode}/{depth}: {n}");
        // The commit resamples bicubic and the preview bilinear, and the preview holds 8 bits, so soft edges differ a
        // little; a stroke of another width or a shadow falling elsewhere would differ over whole bands.
        assert!(sum / n as f64 <= 0.006, "{mode}/{depth}: mean difference {}", sum / n as f64);
        assert!(off * 500 <= n, "{mode}/{depth}: {off} of {n} pixels differ");
        // Something is there to compare: fill, stroke and shadow.
        assert!(committed.px.iter().filter(|p| p[3] > 0.5).count() > 2000, "{mode}/{depth}");
    }
}

/// Groups (like type, shapes and smart objects) preview from a flattened render of the layer,
/// which is read without the layer's own style and opacity: the box applies them itself.
#[test]
fn a_styled_group_previews_with_its_style_once() {
    let mut app = app("rgb", 8);
    app.session
        .edit("group", |doc, active| {
            let id = active.unwrap();
            let at = doc.layers.iter().position(|l| l.id == id).unwrap();
            let mut child = doc.layers.remove(at);
            let style = std::mem::take(&mut child.effects.items);
            let mut group = Layer::group("group", vec![child]);
            group.effects.items = style;
            group.opacity = 0.5;
            *active = Some(group.id);
            doc.layers.insert(at, group);
            Ok(())
        })
        .unwrap();
    begin(&mut app);
    let pv = app.transform_preview.as_ref().unwrap();
    // The texels are the bare pixels over their own bounds: no stroke, no opacity yet.
    assert_eq!(pv.textures.size(), [40, 20]);
    let (texels, _) = pv.textures.level_image(0).unwrap();
    assert!(texels.pixels.iter().all(|p| *p == egui::Color32::from_rgb(0, 0, 255)), "{:?}", texels.pixels.first());
    // The composite has the stroke round them, all of it at the group's 50 %.
    let c = composite(&app, 1.0).unwrap();
    let (fill, stroke) = (at(&c, 80.0, 70.0), at(&c, 57.0, 70.0));
    assert!((fill[3] - 0.5).abs() < 0.01 && fill[2] > 0.9, "{fill:?}");
    assert!((stroke[3] - 0.5).abs() < 0.01 && stroke[0] > 0.9, "{stroke:?}");
    assert_eq!(at(&c, 53.0, 70.0)[3], 0.0);
}

#[test]
fn edits_made_while_the_box_is_open_show_in_the_styled_preview() {
    let mut app = app("rgb", 8);
    begin(&mut app);
    assert!(composite(&app, 1.0).is_some());
    // Opacity.
    edit_layer(&mut app, |l| l.opacity = 0.3);
    let c = composite(&app, 1.0).unwrap();
    assert!((at(&c, 57.0, 70.0)[3] - 0.3).abs() < 0.01 && (at(&c, 80.0, 70.0)[3] - 0.3).abs() < 0.01);
    // Fill 0 %: the pixels go and the stroke stays (the outline-only look).
    edit_layer(&mut app, |l| {
        l.opacity = 1.0;
        l.fill_opacity = 0.0;
    });
    let c = composite(&app, 1.0).unwrap();
    assert_eq!(at(&c, 80.0, 70.0)[3], 0.0);
    assert!(at(&c, 57.0, 70.0)[3] > 0.99);
    // A wider stroke.
    app.run("layer.layerStyle.stroke", json!({"size": 10, "color": "#ff0000", "position": "outside"})).unwrap();
    assert!(at(&composite(&app, 1.0).unwrap(), 52.0, 70.0)[3] > 0.99);
    // The style switched off, then the layer hidden: the box draws the bare pixels (or nothing).
    edit_layer(&mut app, |l| l.effects.enabled = false);
    assert!(composite(&app, 1.0).is_none());
    edit_layer(&mut app, |l| l.effects.enabled = true);
    assert!(composite(&app, 1.0).is_some());
    edit_layer(&mut app, |l| l.visible = false);
    assert!(composite(&app, 1.0).is_none());
}

#[test]
fn layers_without_a_style_and_other_boxes_keep_the_plain_preview() {
    // No style: nothing to composite, also if one is added once the box is open (its texels
    // were not read for it).
    let mut plain = app("rgb", 8);
    edit_layer(&mut plain, |l| l.effects.items.clear());
    begin(&mut plain);
    assert!(composite(&plain, 1.0).is_none());
    plain.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#ff0000"})).unwrap();
    assert!(composite(&plain, 1.0).is_none());
    // The selected part of a styled layer: its style belongs to that part and the rest together.
    let mut part = app("rgb", 8);
    part.run("select.rect", json!({"x": 60, "y": 60, "width": 20, "height": 20})).unwrap();
    begin(&mut part);
    let r = part.ui.transform.as_ref().unwrap().session.rect();
    assert_eq!([r.x0, r.y0, r.x1, r.y1], [60.0, 60.0, 80.0, 80.0]);
    assert!(composite(&part, 1.0).is_none());
    // Transform Selection moves an outline, not the layer.
    let mut outline = app("rgb", 8);
    outline.run("select.rect", json!({"x": 60, "y": 60, "width": 20, "height": 20})).unwrap();
    crate::transform_tool::begin_selection(&mut outline, &egui::Context::default()).unwrap();
    assert!(composite(&outline, 1.0).is_none());
    // Warp mode draws its own mesh.
    let mut warp = app("rgb", 8);
    crate::transform_tool::begin_warp(&mut warp, &egui::Context::default()).unwrap();
    assert!(composite(&warp, 1.0).is_none());
}

// ---- Unlinked masks (#4560) ----

/// [`app`]'s blue block without its style, under a mask hiding x < 80 (the block's left half), linked to the layer or
/// not.
fn masked(linked: bool) -> Box<PhotocraftApp> {
    let mut app = app("rgb", 8);
    edit_layer(&mut app, |l| {
        l.effects.items.clear();
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 80, 160), &[0.0]);
        mask.linked = linked;
        l.mask = Some(mask);
    });
    app
}

/// The box's frame as `[x0, y0, x1, y1]`.
fn frame(app: &PhotocraftApp) -> [f64; 4] {
    let r = app.ui.transform.as_ref().unwrap().session.rect();
    [r.x0, r.y0, r.x1, r.y1]
}

/// The box moved by `dx` from where it opened, `[x0, y0, x1, y1]`.
fn shift(app: &mut PhotocraftApp, opened: [f64; 4], dx: f64) {
    let [x0, y0, x1, y1] = opened;
    set_quad(app, [[x0 + dx, y0], [x1 + dx, y0], [x1 + dx, y1], [x0 + dx, y1]]);
}

/// An unlinked mask stays where it is while the box moves the pixels: it clips them in their new place as the drag
/// goes, not only once the transform is applied.
#[test]
fn an_unlinked_mask_clips_the_moving_pixels_where_it_stays() {
    let mut app = masked(false);
    begin(&mut app);
    let opened = frame(&app);
    assert_eq!(opened, [60.0, 60.0, 100.0, 80.0]);
    let c = composite(&app, 1.0).expect("the box clips the moving pixels with the mask that stays");
    assert_eq!(at(&c, 70.0, 70.0)[3], 0.0, "the mask hides the block's left half");
    assert!(at(&c, 90.0, 70.0)[3] > 0.99, "and shows its right half");
    // 30 px to the left the whole block is under the hiding part of the mask; 30 px to the right, under the revealing
    // part, its left half (hidden before) included.
    shift(&mut app, opened, -30.0);
    let c = composite(&app, 1.0).unwrap();
    for x in [32.0, 50.0, 68.0] {
        assert_eq!(at(&c, x, 70.0)[3], 0.0, "x {x}: hidden where the mask stays");
    }
    shift(&mut app, opened, 30.0);
    let c = composite(&app, 1.0).unwrap();
    for x in [92.0, 110.0, 128.0] {
        let p = at(&c, x, 70.0);
        assert!(p[3] > 0.99 && p[2] > 0.9, "x {x}: shown where the mask reveals: {p:?}");
    }
    // A linked mask moves with the pixels: the texels carry it and the box draws them as they are (#205).
    let mut linked = masked(true);
    begin(&mut linked);
    assert!(composite(&linked, 1.0).is_none());
}

/// A group previews from a flattened render of itself, which must leave its unlinked mask out: baked into the moving
/// texels, the mask would move with them.
#[test]
fn a_group_with_an_unlinked_mask_previews_with_the_mask_in_place() {
    let mut app = masked(false);
    group_with_its_mask(&mut app);
    begin(&mut app);
    let opened = frame(&app);
    assert_eq!(opened, [60.0, 60.0, 100.0, 80.0]);
    let (texels, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap();
    assert!(texels.pixels.iter().all(|p| p.a() == 255), "the moving texels are the whole block, unmasked");
    shift(&mut app, opened, 30.0);
    let c = composite(&app, 1.0).expect("the group's mask clips the moving pixels where it stays");
    for x in [92.0, 110.0, 128.0] {
        assert!(at(&c, x, 70.0)[3] > 0.99, "x {x}: shown where the mask reveals");
    }
    shift(&mut app, opened, -30.0);
    let c = composite(&app, 1.0).unwrap();
    assert_eq!(at(&c, 50.0, 70.0)[3], 0.0, "hidden where the mask stays");
}

/// The active layer of [`masked`] put in a group, which takes its mask.
fn group_with_its_mask(app: &mut PhotocraftApp) {
    app.session
        .edit("group", |doc, active| {
            let id = active.unwrap();
            let at = doc.layers.iter().position(|l| l.id == id).unwrap();
            let mut child = doc.layers.remove(at);
            let mask = child.mask.take();
            let mut group = Layer::group("group", vec![child]);
            group.mask = mask;
            *active = Some(group.id);
            doc.layers.insert(at, group);
            Ok(())
        })
        .unwrap();
}

/// A group's flattened texels are read without its opacity, which the composite lays on: once, as the document shows
/// it.
#[test]
fn a_group_with_an_unlinked_mask_previews_at_its_opacity_once() {
    let mut app = masked(false);
    group_with_its_mask(&mut app);
    edit_layer(&mut app, |l| l.opacity = 0.5);
    app.sync_views();
    let (id, mut solo) = (active(&app), (*app.session.active().unwrap().doc).clone());
    for l in solo.layers.iter_mut() {
        l.visible = l.id == id;
    }
    let shown = photocraft_compose::render(&solo, photocraft_geom::Rect::new(90, 70, 91, 71)).px[0][3];
    assert!((shown - 0.5).abs() < 0.05, "the document shows the group at half opacity: {shown}");
    begin(&mut app);
    let c = composite(&app, 1.0).expect("the group's mask clips the moving pixels where it stays");
    let a = at(&c, 90.0, 70.0)[3];
    assert!((a - shown).abs() < 0.05, "the box shows the group as the document does: {a}, not {shown} twice over");
}

/// Zoomed out, the composite has fewer texels than the document has columns: the mask is read under each of them, and
/// still hides the block's left half.
#[test]
fn an_unlinked_mask_clips_a_reduced_preview() {
    let mut app = masked(false);
    begin(&mut app);
    let c = composite(&app, 0.25).expect("the box clips the moving pixels with the mask that stays");
    assert!(c.1.scale < 1.0, "the composite is reduced: {}", c.1.scale);
    assert_eq!(at(&c, 64.0, 70.0)[3], 0.0, "hidden where the mask hides");
    assert!(at(&c, 96.0, 70.0)[3] > 0.9, "shown where it reveals");
}

/// The box shows what the commit leaves: the moved block clipped by the mask that stayed.
#[test]
fn the_unlinked_mask_preview_matches_the_commit() {
    let mut app = masked(false);
    begin(&mut app);
    let opened = frame(&app);
    // 15 px to the right: the block is 75..115, and the mask still hides 75..80 of it.
    shift(&mut app, opened, 15.0);
    let (shown, plan) = composite(&app, 1.0).unwrap();
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none(), "committed");
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    assert!(st.doc.layer(id).unwrap().mask.as_ref().is_some_and(|m| m.value(77, 70) < 0.01), "the mask stayed");
    let mut solo = (*st.doc).clone();
    for l in solo.layers.iter_mut() {
        l.visible = l.id == id;
    }
    let s = plan.shown;
    let committed = photocraft_compose::render(&solo, photocraft_geom::Rect::new(s.x0, s.y0, s.x1, s.y1));
    assert_eq!(shown.pixels.len(), committed.px.len(), "the preview covers what the commit renders");
    for (i, (a, b)) in shown.pixels.iter().zip(&committed.px).enumerate() {
        let a = f32::from(a.a()) / 255.0;
        assert!((a - b[3]).abs() < 0.05, "pixel {i}: preview alpha {a}, committed {}", b[3]);
    }
    assert!(committed.px.iter().any(|p| p[3] > 0.99), "something shows");
    let width = s.width() as usize;
    let hidden: Vec<f32> = committed
        .px
        .iter()
        .enumerate()
        .filter(|(i, _)| (75..80).contains(&(s.x0 + (i % width) as i32)) && (60..80).contains(&(s.y0 + (i / width) as i32)))
        .map(|(_, p)| p[3])
        .collect();
    assert!(!hidden.is_empty() && hidden.iter().all(|a| *a < 0.01), "the mask hides 75..80 of the block: {hidden:?}");
}

/// Warp draws a flattened layer's texels with no composite: they carry its unlinked mask again, and the box's texels
/// come back without it on leaving Warp.
#[test]
fn warp_on_a_smart_object_keeps_its_unlinked_mask() {
    let mut app = app("rgb", 8);
    edit_layer(&mut app, |l| l.effects.items.clear());
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    edit_layer(&mut app, |l| {
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 80, 160), &[0.0]);
        mask.linked = false;
        l.mask = Some(mask);
    });
    app.sync_views();
    begin(&mut app);
    let alphas = |app: &PhotocraftApp| -> Vec<u8> {
        let (texels, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap();
        texels.pixels.iter().map(|p| p.a()).collect()
    };
    assert!(composite(&app, 1.0).is_some(), "the box clips the smart object with its mask in place");
    assert!(alphas(&app).iter().all(|a| *a == 255), "the box's texels leave the mask to the composite");
    let ctx = app.ctx().clone();
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    assert!(app.ui.transform.as_ref().unwrap().session.warp().is_some(), "in Warp");
    let warp = alphas(&app);
    assert!(warp.contains(&0) && warp.contains(&255), "Warp's texels carry the mask");
    crate::transform_tool::leave_warp(&mut app);
    assert!(alphas(&app).iter().all(|a| *a == 255), "the box's texels are back");
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    assert!(alphas(&app).contains(&0), "and Warp's again");
    // The mask switched off while the box is open: Warp's texels made before don't come back.
    crate::transform_tool::leave_warp(&mut app);
    edit_layer(&mut app, |l| l.mask.as_mut().unwrap().enabled = false);
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    assert!(alphas(&app).iter().all(|a| *a == 255), "Warp's texels without the mask that is off");
    crate::transform_tool::leave_warp(&mut app);
    assert!(alphas(&app).iter().all(|a| *a == 255), "nor the box's");
}

/// Warp's texels are the box's with the mask applied, not a render of the layer as it is now: hidden while the box is
/// open, the layer still has its pixels there for when it is shown again.
#[test]
fn warp_on_a_hidden_smart_object_keeps_its_pixels() {
    let mut app = app("rgb", 8);
    edit_layer(&mut app, |l| l.effects.items.clear());
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    edit_layer(&mut app, |l| {
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 80, 160), &[0.0]);
        mask.linked = false;
        l.mask = Some(mask);
    });
    app.sync_views();
    begin(&mut app);
    edit_layer(&mut app, |l| l.visible = false);
    let ctx = app.ctx().clone();
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    let (texels, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap();
    let alphas: Vec<u8> = texels.pixels.iter().map(|p| p.a()).collect();
    assert!(alphas.contains(&255) && alphas.contains(&0), "Warp's texels keep the pixels, with the mask");
}

/// Warp's texels take a feathered unlinked mask as the document has it: the feather blurs in the
/// hiding part of the mask past the texels' left edge, so that edge stays partly hidden.
#[test]
fn warp_keeps_the_feather_of_an_unlinked_mask_at_the_texels_edge() {
    let mut app = app("rgb", 8);
    edit_layer(&mut app, |l| l.effects.items.clear());
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    // Hidden left of the block (x < 60), feathered across its left edge.
    edit_layer(&mut app, |l| {
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 60, 160), &[0.0]);
        mask.linked = false;
        mask.feather = 10.0;
        l.mask = Some(mask);
    });
    app.sync_views();
    let (id, mut solo) = (active(&app), (*app.session.active().unwrap().doc).clone());
    for l in solo.layers.iter_mut() {
        l.visible = l.id == id;
    }
    let shown = photocraft_compose::render(&solo, photocraft_geom::Rect::new(60, 70, 61, 71)).px[0][3];
    assert!(shown < 0.9, "the document shows the block's left edge partly hidden: {shown}");
    begin(&mut app);
    let ctx = app.ctx().clone();
    crate::transform_tool::enter_warp(&mut app, &ctx).unwrap();
    let (texels, _) = app.transform_preview.as_ref().unwrap().textures.level_image(0).unwrap();
    let [w, h] = texels.size;
    let edge = f32::from(texels.pixels[(h / 2) * w].a()) / 255.0;
    assert!((edge - shown).abs() < 0.1, "Warp's left edge as the document shows it: {edge}, not {shown}");
}

/// View › Show Active Layer Only (#9705): a Multiply layer's box blends with what the view draws under it, not with
/// the layers it hides. Over the hidden blue Background it shows its own red, as the canvas does without the box.
#[test]
fn a_blending_layer_meets_only_what_show_active_layer_only_draws() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 40, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    edit_layer(&mut app, |l| l.blend = photocraft_color::BlendMode::Multiply);
    app.sync_views();
    begin(&mut app);
    let blended = composite(&app, 1.0).expect("the box blends the layer with the Background");
    let [r, g, b, _] = at(&blended, 80.0, 70.0);
    assert!(r < 0.05 && g < 0.05 && b < 0.05, "red times blue is black: {:?}", [r, g, b]);
    crate::transform_tool::cancel(&mut app);

    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    app.sync_views();
    begin(&mut app);
    let alone = composite(&app, 1.0).expect("the box still composites the blend");
    let [r, g, b, a] = at(&alone, 80.0, 70.0);
    assert!(r > 0.95 && g < 0.05 && b < 0.05 && a > 0.95, "the view hides the Background: red as it is {:?}", [r, g, b, a]);
    crate::transform_tool::cancel(&mut app);
}
