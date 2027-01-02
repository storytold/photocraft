use super::*;
use crate::control::dialogs::workspace_ui;
use craft::imaging::ui::liquify::{BackdropMode, BackdropUse, LiquifySettings};
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use photocraft_engine::color_cmds::ColorExt;

const KEY: &str = "filter.liquify";

/// The hosted Liquify workspace's value.
fn ws(app: &mut PhotocraftApp) -> &mut LiquifyWorkspace {
    app.framework.dialogs.get_mut::<Hosted>().expect("the Liquify workspace is open").workspace_mut()
}

/// The app's side of the open Liquify workspace.
fn la(app: &PhotocraftApp) -> &LiquifyApp {
    app.liquify.as_ref().expect("the Liquify app state exists")
}

/// The app's field, proxy and pictures (`take` writes them under the same lock).
fn eng(app: &PhotocraftApp) -> MutexGuard<'_, Engine> {
    lock(&la(app).engine)
}

fn is_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.is_open::<Hosted>()
}

/// Runs one frame: the workspace's pass reports the events it queued, and the app applies them to its field.
fn settle(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    crate::canvas::testing::frame(app);
}

/// The open workspace's facts (`describe`).
fn facts(app: &PhotocraftApp) -> Value {
    describe(app).expect("the Liquify workspace is open")
}

/// A control request to the Liquify workspace, then the events it produced.
fn ctl(app: &mut PhotocraftApp, v: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    let r = workspace_ui(app, &ctx, KEY, &v);
    settle(app, &ctx);
    r
}

/// Opens the workspace and runs its first frame: the pass reads the remembered settings and asks for the backdrop.
fn open_ws(app: &mut PhotocraftApp) -> Result<(), String> {
    let ctx = app.ctx().clone();
    open(app, &ctx)?;
    crate::canvas::testing::frame(app);
    Ok(())
}

/// The workspace's stroke of `tool` with the default brush at `size`.
fn stroke_with(tool: StepTool, size: f64, points: &[[f64; 2]]) -> StepStroke {
    let mut brush = LiquifySettings::default().brush;
    brush.size = size;
    StepStroke::new(tool, &brush, points.iter().map(|p| [p[0], p[1], 1.0]).collect())
}

/// The engine's form of `stroke`, as `filter.liquify` takes it.
fn engine_of(stroke: &StepStroke) -> LiquifyStroke {
    engine_stroke(stroke).expect("a painting tool")
}

/// Records `stroke` in the workspace and lets the app apply it.
fn perform(app: &mut PhotocraftApp, stroke: StepStroke) {
    let ctx = app.ctx().clone();
    ws(app).perform(LiquifyStep::Stroke(stroke));
    settle(app, &ctx);
}

fn undo(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ws(app).undo();
    settle(app, &ctx);
}

fn redo(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    ws(app).redo();
    settle(app, &ctx);
}

fn strokes(app: &PhotocraftApp) -> u64 {
    facts(app)["strokes"].as_u64().unwrap()
}

fn redo_len(app: &PhotocraftApp) -> u64 {
    facts(app)["redo"].as_u64().unwrap()
}

/// A three-point stroke through the middle of the test layer, for the tests that need a visible warp.
fn sweep(app: &mut PhotocraftApp, y: f64) {
    perform(app, stroke_with(StepTool::ForwardWarp, 50.0, &[[40.0, y], [60.0, y + 2.0], [80.0, y]]));
}

fn app_with_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 120, "height": 80, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let s = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 10..70 {
                for x in 10..110 {
                    let v = ((x / 5 + y / 5) % 2) as f32;
                    s.write_pixel(x, y, &[v, 0.3, 1.0 - v, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

#[test]
fn native_component_liquify_preserves_proxy_detail_and_captured_commit_targets() {
    for mode in ["rgb", "cmyk", "lab"] {
        for depth in [8, 16, 32] {
            for alpha in [true, false] {
                let fixture = crate::distort_ui::component_tests::app(mode, depth);
                let mut app = if alpha { fixture } else { crate::distort_ui::component_tests::without_alpha(fixture) };
                open_ws(&mut app).unwrap();
                let layer = la(&app).layer;
                let (before, bounds) = {
                    let e = eng(&app);
                    (e.source.clone(), e.canvas)
                };
                {
                    let e = eng(&app);
                    let mut field = LiquifyField::new(bounds, 8.0);
                    field.d.fill([2.0, 0.0]);
                    let mut out = vec![[0; 4]; 64 * 48];
                    assert!(render_components(&before, bounds, &field, 1.0, &e.target, bounds, bounds, &mut out, None));
                    for y in 0..48 {
                        for x in 0..64 {
                            let mut native = before.pixel(x, y);
                            for k in [0, 2] {
                                native[k] = before.sample_channel((x + 2).min(63), y, k);
                            }
                            let rgba = photocraft_raster::to_rgba(&before.format(), &native);
                            let expected = [rgba[0] * rgba[3], rgba[1] * rgba[3], rgba[2] * rgba[3], rgba[3]].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
                            assert!(out[(y * 64 + x) as usize].iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1), "{mode}@{depth}");
                        }
                    }
                }
                perform(&mut app, stroke_with(StepTool::ForwardWarp, 30.0, &[[24.0, 24.0], [34.0, 24.0]]));
                {
                    let e = eng(&app);
                    let mut detail = vec![[0; 4]; 64 * 48];
                    assert!(render_components(&before, bounds, &e.field, 1.0, &e.target, bounds, bounds, &mut detail, e.display.as_deref()));
                    assert_eq!(e.out, detail, "proxy at 100% equals the detail path");
                }
                app.run("channel.target", json!({"channel":{"color":1}})).unwrap();
                ctl(&mut app, json!({"commit": true})).unwrap();
                let after = app.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
                crate::distort_ui::component_tests::protected(&before, after, bounds);
                assert_ne!(after.read_region(bounds), before.read_region(bounds));
            }
        }
    }
}

#[test]
fn a_zoomed_read_covers_only_the_asked_region_and_a_stroke_reports_its_damage() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    let read = |app: &PhotocraftApp| {
        let mut image = ColorImage::filled([30, 20], Color32::TRANSPARENT);
        eng(app).read(pixel_rect(Rect::new(45, 30, 75, 50)), 1, &mut image);
        image.pixels
    };
    let before = read(&app);
    let revision = eng(&app).revision;
    assert_eq!(before.len(), 30 * 20, "one texel per document pixel of the region");

    perform(&mut app, stroke_with(StepTool::ForwardWarp, 24.0, &[[50.0, 40.0], [58.0, 40.0]]));
    assert_ne!(read(&app), before, "a brush update changes what the region reads");
    let damage = eng(&app).damage(revision).expect("the ring still holds the stroke");
    assert!(damage.x1 - damage.x0 < 120 && damage.y1 - damage.y0 < 80, "the stroke damages part of the picture, not all of it");
}

#[test]
fn reopening_liquify_on_another_layer_requires_a_full_read() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    let first_open = eng(&app).revision;
    sweep(&mut app, 40.0);
    let after_stroke = eng(&app).revision;
    ctl(&mut app, json!({"commit": true})).unwrap();

    app.run("layer.new.layer", json!({})).unwrap();
    app.run("paint.stroke", json!({"points": [[10, 10], [30, 20]], "size": 6, "color": "#ff0000"})).unwrap();
    open_ws(&mut app).unwrap();
    let next = eng(&app);
    assert_ne!(next.revision, first_open, "a cached untouched tile belongs to the previous layer");
    assert!(next.damage(after_stroke).is_none(), "the previous layer's last frame cannot be updated incrementally");
}

/// #7609: what each Show Backdrop › Use shows, and that a remembered Use opens on All Layers.
#[test]
fn backdrop_use_and_mode() {
    // All Layers is the document with the liquified layer in it; one layer is that layer alone.
    let app = app_with_layer();
    let st = app.session.active().unwrap();
    let (layer, background) = (st.active_layer.unwrap(), st.doc.layers[0].id);
    let at = |doc: &Document| photocraft_compose::render(doc, Rect::new(10, 10, 11, 11)).px[0];
    let own = at(&st.doc);
    assert_eq!(at(&backdrop_doc(&st.doc, None)), own, "All Layers");
    assert_eq!(at(&backdrop_doc(&st.doc, Some(layer.0))), own, "the liquified layer alone");
    assert_ne!(at(&backdrop_doc(&st.doc, Some(background.0))), own, "the Background alone");
    assert_eq!(at(&backdrop_doc(&st.doc, Some(9999))), own, "a layer that's gone: All Layers");
    // A hidden layer shows when it is the one used.
    let mut hidden = (*st.doc).clone();
    hidden.layer_mut(layer).unwrap().visible = false;
    assert_eq!(at(&backdrop_doc(&hidden, Some(layer.0))), own, "the hidden liquified layer, alone");
    // A remembered Use is a layer of another document: Liquify opens on All Layers.
    let mut app = app_with_layer();
    let ctx = app.ctx().clone();
    let mut remembered = LiquifySettings::default();
    remembered.backdrop = BackdropUse::Layer(42);
    remembered.backdrop_mode = BackdropMode::Blend;
    set_saved_value(&ctx, &REMEMBERED, Some(remembered));
    open_ws(&mut app).unwrap();
    let s = ws(&mut app).settings();
    assert!(matches!(s.backdrop, BackdropUse::AllLayers), "the layer is not kept");
    assert!(matches!(s.backdrop_mode, BackdropMode::Blend), "the mode is kept");
}

/// #18359: Show Backdrop keeps the document's detail. A full-resolution read shows every pixel, and a coarser one
/// averages the pixels each texel covers instead of picking one of them.
#[test]
fn backdrop_keeps_document_detail() {
    // A document of one-pixel white and black columns, wider than the preview proxy and of odd width.
    let (w, h) = (PROXY_SIDE as i32 * 2 + 101, 16);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": w, "height": h, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let s = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..h {
                for x in 0..w {
                    let v = ((x + 1) % 2) as f32;
                    s.write_pixel(x, y, &[v, v, v, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    let canvas = Rect::new(0, 0, w, h);
    let image = load_backdrop(&app, None, canvas);
    let view = BackdropView(Arc::new(Mutex::new(Backdrop { image, of: None, canvas, revision: 0 })));
    // `n` texels at `factor` from document column `x` (canvas-relative), over the full height.
    let read = |x: i32, factor: u32, n: usize| {
        let x0 = canvas.x0 + x;
        let mut out = ColorImage::filled([n, 1], Color32::TRANSPARENT);
        view.read(PixelRect::new(x0, canvas.y0, x0 + n as i32 * factor as i32, canvas.y0 + factor as i32), factor, &mut out);
        out.pixels
    };
    assert!(read(1000, 1, 8).windows(2).all(|p| p[0] != p[1]), "neighbouring texels differ as the document's columns do");
    // On a level's grid, off it, at a factor that isn't a power of two, and up to the last column.
    for (x, factor) in [(1000, 2), (1000, 4), (1000, 8), (1001, 4), (1000, 3), (w - 64, 8)] {
        let texels = read(x, factor, 8);
        assert!(texels.iter().all(|c| c.r() > 0 && c.r() < 255 && c.a() == 255), "x {x}, factor {factor}: each texel mixes the columns it covers");
    }
}

/// `n` texels of `px` (`w` columns) at `factor` from column `x`, one texel high.
fn backdrop_row(px: &[[f32; 4]], w: usize, x: i32, factor: u32, n: usize) -> Vec<Color32> {
    let b = BackdropPixels::new(px, w, px.len() / w, None).expect("a backdrop");
    let mut out = ColorImage::filled([n, 1], Color32::TRANSPARENT);
    b.read(PixelRect::new(x, 0, x + n as i32 * factor as i32, factor as i32), factor, &mut out);
    out.pixels
}

/// A texel past the canvas's edge covers transparent pixels, at a power-of-two factor as at any other.
#[test]
fn backdrop_edge_texel_keeps_partial_coverage() {
    let white = vec![[1.0; 4]; 5 * 4];
    let edge = backdrop_row(&white, 5, 4, 4, 1)[0];
    assert!(edge.a() > 0 && edge.a() < 255, "a texel with one of its four columns on the canvas is part transparent: {edge:?}");
    assert_eq!(backdrop_row(&white, 5, 0, 4, 1)[0].a(), 255, "a texel inside the canvas stays opaque");
}

/// A read off a level's grid takes in only the pixels of each texel's own footprint.
#[test]
fn backdrop_off_grid_read_excludes_neighbours() {
    let px: Vec<[f32; 4]> = (0..8 * 2).map(|i| if i % 8 == 0 { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] }).collect();
    let texels = backdrop_row(&px, 8, 1, 2, 3);
    assert!(texels.iter().all(|c| c.r() == 0 && c.a() == 255), "columns 1.. are black: {texels:?}");
}

/// #418: the brush settings survive Cancel, OK and Esc, and come back the next time Liquify opens.
#[test]
fn brush_settings_are_remembered_between_uses() {
    let mut app = app_with_layer();
    let ctx = app.ctx().clone();
    open_ws(&mut app).unwrap();
    let fresh = ws(&mut app).settings().clone();
    assert_eq!((fresh.brush.density, fresh.tool), (50.0, StepTool::ForwardWarp), "first use: the defaults");
    let set = json!({"tool": "twirlCw", "size": 37, "density": 85, "pressure": 60, "rate": 30, "showMesh": true, "meshSize": "large", "showBackdrop": true, "backdropOpacity": 25});
    ctl(&mut app, set).unwrap();
    let changed = serde_json::to_value(ws(&mut app).settings()).unwrap();
    assert_ne!(changed, serde_json::to_value(&fresh).unwrap());
    ctl(&mut app, json!({"cancel": true})).unwrap();
    assert!(!is_open(&app));
    open_ws(&mut app).unwrap();
    assert_eq!(serde_json::to_value(ws(&mut app).settings()).unwrap(), changed, "Cancel keeps the settings");
    // OK and Esc keep the latest settings too.
    ctl(&mut app, json!({"density": 90})).unwrap();
    ctl(&mut app, json!({"commit": true})).unwrap();
    open_ws(&mut app).unwrap();
    assert_eq!(ws(&mut app).settings().brush.density, 90.0);
    ctl(&mut app, json!({"density": 70})).unwrap();
    ctl(&mut app, json!({"cancel": true})).unwrap();
    assert_eq!(saved_value::<Option<LiquifySettings>>(&ctx, &REMEMBERED).expect("stored").brush.density, 70.0);
}

/// Follow-up to #1494 / #1484: a reversed twirl replays the same after undo and redo.
#[test]
fn alt_reversed_twirl_survives_replay_undo_and_redo() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    perform(&mut app, stroke_with(StepTool::TwirlCounterclockwise, 36.0, &[[53.0, 40.0], [58.0, 41.0]]));
    let first = eng(&app).field.clone();
    perform(&mut app, stroke_with(StepTool::TwirlClockwise, 36.0, &[[70.0, 40.0], [75.0, 42.0]]));
    let both = eng(&app).field.clone();
    assert_ne!(first, both);
    assert_eq!(strokes(&app), 2);

    undo(&mut app);
    assert_eq!(strokes(&app), 1);
    assert_eq!(redo_len(&app), 1);
    assert_eq!(eng(&app).field, first, "undo replays the reversed twirl alone");

    redo(&mut app);
    assert_eq!(strokes(&app), 2);
    assert_eq!(redo_len(&app), 0);
    assert_eq!(eng(&app).field, both, "redo replays both strokes the same");
}

#[test]
fn dialog_strokes_match_the_engine_and_commit_once() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    let before_pixels = layer_pixels(&app);
    let warp = stroke_with(StepTool::ForwardWarp, 40.0, &[[40.0, 40.0], [48.0, 41.0], [56.0, 40.0]]);
    perform(&mut app, warp.clone());
    perform(&mut app, stroke_with(StepTool::Bloat, 40.0, &[[80.0, 40.0], [80.0, 40.0]]));
    assert_eq!(strokes(&app), 2);
    assert_eq!(redo_len(&app), 0);
    assert!(eng(&app).field.max_displacement() > 3.0);
    undo(&mut app);
    assert_eq!((strokes(&app), redo_len(&app)), (1, 1));
    redo(&mut app);
    assert_eq!((strokes(&app), redo_len(&app)), (2, 0));
    undo(&mut app);
    let cell = eng(&app).cell;
    let before = app.session.active().unwrap().history.past_len();
    ctl(&mut app, json!({"commit": true})).unwrap();
    assert!(!is_open(&app));
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    // The pixels are the command's for the one stroke left.
    let mut reference = app_with_layer();
    let layer = reference.session.active().unwrap().active_layer.unwrap();
    reference.run("filter.liquify", json!({"strokes": [serde_json::to_value(engine_of(&warp)).unwrap()], "meshSize": cell, "layer": layer.0})).unwrap();
    assert_eq!(layer_pixels(&app), layer_pixels(&reference));
    assert_ne!(layer_pixels(&app), before_pixels);
}

#[test]
fn undo_rerenders_the_proxy_before_the_next_texture_upload() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    perform(&mut app, stroke_with(StepTool::ForwardWarp, 40.0, &[[35.0, 40.0], [55.0, 40.0]]));
    perform(&mut app, stroke_with(StepTool::ForwardWarp, 40.0, &[[70.0, 40.0], [90.0, 40.0]]));

    let before = eng(&app).out.clone();
    undo(&mut app);
    assert_eq!(strokes(&app), 1);
    let d = eng(&app);
    assert_ne!(d.out, before, "undo must update the pixels shown by the existing texture");

    let mut expected = vec![[0u8; 4]; d.proxy.w * d.proxy.h];
    d.proxy.render(&d.field, [0, 0, d.proxy.w, d.proxy.h], &mut expected);
    assert_eq!(d.out, expected, "dirty upload source must match the rebuilt field");
}

/// A freeze lasso reaches the app's freeze mask, and Alt (amount 0) thaws it; undo replays the first lasso.
#[test]
fn freeze_lasso_records_a_stroke_and_clears_redo() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    let lasso = |r: [f64; 4], amount: f64| {
        let mut s = stroke_with(StepTool::FreezeLasso, 30.0, &[[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]], [r[0], r[1]]]);
        s.amount = Some(amount);
        s
    };
    perform(&mut app, lasso([20.0, 20.0, 80.0, 60.0], 1.0));
    assert_eq!(strokes(&app), 1);
    assert_eq!(eng(&app).field.freeze_at(50.0, 40.0), 1.0, "frozen inside");
    assert_eq!(eng(&app).field.freeze_at(5.0, 5.0), 0.0, "not outside");
    perform(&mut app, lasso([40.0, 30.0, 60.0, 50.0], 0.0));
    assert_eq!(eng(&app).field.freeze_at(50.0, 40.0), 0.0, "Alt thaws");
    assert_eq!(eng(&app).field.freeze_at(25.0, 25.0), 1.0);
    undo(&mut app);
    assert_eq!(eng(&app).field.freeze_at(50.0, 40.0), 1.0, "undo replays the first lasso");
    assert_eq!(redo_len(&app), 1);
    perform(&mut app, lasso([0.0, 0.0, 10.0, 10.0], 1.0));
    assert_eq!(redo_len(&app), 0, "a new lasso clears redo");
}

/// A smart object with a Liquify smart filter (one stroke, mesh size 3) and a Gaussian Blur
/// above it.
fn smart_liquify_app() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = app_with_layer();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let stroke = json!({"tool": "forwardWarp", "size": 40, "points": [[40.0, 40.0, 1.0], [48.0, 41.0, 1.0], [56.0, 40.0, 1.0]]});
    app.run("filter.liquify", json!({"strokes": [stroke], "meshSize": 3.0})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    (app, layer)
}

fn smart(app: &PhotocraftApp, layer: LayerId) -> photocraft_doc::SmartObject {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        photocraft_doc::LayerContent::Smart(sm) => sm.clone(),
        _ => panic!("not a smart object"),
    }
}

fn drag(app: &mut PhotocraftApp, from: f64, to: f64) {
    perform(app, stroke_with(StepTool::ForwardWarp, 40.0, &[[from, 40.0], [to, 40.0]]));
}

#[test]
fn smart_filter_double_click_edits_the_recorded_liquify() {
    let (mut app, layer) = smart_liquify_app();
    let ctx = app.ctx().clone();
    let steps = app.session.active().unwrap().history.past_len();
    let sm = smart(&app, layer);
    let recorded = sm.smart_filters[0].params["strokes"].as_array().unwrap().len();
    assert_eq!(recorded, 1);

    crate::smart_ui::open_editor(&mut app, &ctx, layer.0, &sm, 0);
    let ids: Vec<_> = app.framework.dialogs.stack().ids().collect();
    assert_eq!(ids.len(), 1, "the Liquify workspace only, no generic parameter form");
    assert_eq!(crate::distort_ui::modal_workspace(&app), Some(KEY));
    assert_eq!((la(&app).smart_filter, eng(&app).cell), (Some(0), 3.0));
    assert_eq!(strokes(&app), 1, "the recorded stroke is loaded");
    assert!(eng(&app).field.max_displacement() > 0.0, "and replayed into the field");
    // The preview starts from the pixels below the filter (no liquify, no blur).
    let below = photocraft_engine::smart_cmds::render_below_filter(&app.session.active().unwrap().doc, &sm, 0).unwrap().unwrap();
    let e = eng(&app);
    assert_eq!(e.source.read_region(e.canvas), below.read_region(e.canvas));
    drop(e);

    drag(&mut app, 70.0, 84.0);
    ctl(&mut app, json!({"commit": true})).unwrap();
    assert!(!is_open(&app));
    let sm = smart(&app, layer);
    assert_eq!(sm.smart_filters.len(), 2, "edited in place, not added");
    assert_eq!(sm.smart_filters[0].command, photocraft_engine::distort_cmds::LIQUIFY);
    assert_eq!(sm.smart_filters[0].params["strokes"].as_array().map(Vec::len), Some(2));
    assert_eq!(sm.smart_filters[0].params["meshSize"], json!(3.0));
    assert_eq!(sm.smart_filters[1].command, "filter.blur.gaussianBlur");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(smart(&app, layer).smart_filters[0].params["strokes"].as_array().map(Vec::len), Some(1));
}

#[test]
fn smart_filter_cancel_keeps_and_restore_all_clears_the_recorded_strokes() {
    let (mut app, layer) = smart_liquify_app();
    let ctx = app.ctx().clone();
    let steps = app.session.active().unwrap().history.past_len();
    let params = smart(&app, layer).smart_filters[0].params.clone();

    open_smart_filter(&mut app, &ctx, layer, 0).unwrap();
    drag(&mut app, 70.0, 84.0);
    ctl(&mut app, json!({"cancel": true})).unwrap();
    assert_eq!(smart(&app, layer).smart_filters[0].params, params, "Cancel leaves the filter as it was");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);

    // OK after Restore All keeps the filter, with no strokes.
    open_smart_filter(&mut app, &ctx, layer, 0).unwrap();
    ctl(&mut app, json!({"restoreAll": true})).unwrap();
    ctl(&mut app, json!({"commit": true})).unwrap();
    let sm = smart(&app, layer);
    assert_eq!(sm.smart_filters.len(), 2);
    assert_eq!(sm.smart_filters[0].params["strokes"], json!([]));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn open_smart_filter_rejects_other_filters_and_layers() {
    let (mut app, layer) = smart_liquify_app();
    let ctx = app.ctx().clone();
    assert!(open_smart_filter(&mut app, &ctx, layer, 1).is_err(), "the Gaussian Blur");
    assert!(open_smart_filter(&mut app, &ctx, layer, 9).is_err(), "no such filter");
    let mut plain = app_with_layer();
    let pixels = plain.session.active().unwrap().active_layer.unwrap();
    assert!(open_smart_filter(&mut plain, &ctx, pixels, 0).is_err(), "not a smart object");
    assert!(app.liquify.is_none() && plain.liquify.is_none());
}

/// OK on a smart filter that is gone: the engine's reason shows in the status line, the workspace stays open
/// (the held OK is answered with `Err`) and nothing is recorded.
#[test]
fn smart_filter_edit_that_cannot_be_applied_reports_the_error() {
    let (mut app, layer) = smart_liquify_app();
    let ctx = app.ctx().clone();
    open_smart_filter(&mut app, &ctx, layer, 0).unwrap();
    drag(&mut app, 70.0, 84.0);
    app.session.execute("layer.smartFilter.clearSmartFilters", json!({"layer": layer.0})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    let _ = ctl(&mut app, json!({"commit": true}));
    assert!(is_open(&app), "a refused OK leaves the workspace open");
    let status = app.ui.status.clone();
    assert!(status.contains("no smart filters"), "{status}");
    assert!(smart(&app, layer).smart_filters.is_empty());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}

/// OK after the layer was deleted: the same, for a plain layer.
#[test]
fn liquify_that_cannot_be_applied_reports_the_error() {
    let mut app = app_with_layer();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    open_ws(&mut app).unwrap();
    drag(&mut app, 40.0, 56.0);
    assert_eq!(strokes(&app), 1);
    app.session.execute("layer.delete", json!({"layer": layer.0})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    let _ = ctl(&mut app, json!({"commit": true}));
    assert!(is_open(&app), "a refused OK leaves the workspace open");
    assert!(!app.ui.status.is_empty());
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
}

/// Opens the workspace `key` with `open`, checks it is the one on the host, and cancels it.
fn opens_and_cancels(app: &mut PhotocraftApp, key: &str, what: &str, open: impl FnOnce(&mut PhotocraftApp) -> Result<(), String>) {
    open(app).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(crate::distort_ui::modal_workspace(app), Some(key), "{what}");
    let ctx = app.ctx().clone();
    workspace_ui(app, &ctx, key, &json!({"cancel": true})).unwrap_or_else(|e| panic!("{what}: cancel: {e}"));
    assert_eq!(crate::distort_ui::modal_workspace(app), None, "{what} is cancelled");
}

/// Liquify's OK targets the same surface as a command without an explicit target.
/// Adaptive Wide Angle is greyed out on an alpha channel or the Quick Mask, as in Photoshop
/// (#10457).
#[test]
fn workspaces_follow_their_command_with_a_mask_channel_or_quick_mask_targeted() {
    let setup = |case: &str| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.rect", json!({"x": 20, "y": 16, "width": 16, "height": 16})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        match case {
            "mask" => drop(app.run("layer.layerMask.revealAll", json!({})).unwrap()),
            "alpha" => {
                app.run("channel.new", json!({"fill": "black"})).unwrap();
                app.run("channel.target", json!({"channel": 0})).unwrap();
            }
            _ => {
                // Liquify deforms the Quick Mask (#10457): give it an edge for the stroke to move.
                app.run("select.rect", json!({"x": 24, "y": 12, "width": 16, "height": 24})).unwrap();
                app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            }
        }
        app.sync_views();
        app
    };
    let surfaces = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
        (
            l.surface().cloned(),
            l.mask.as_ref().map(|m| m.surface.clone()),
            st.doc.channels.iter().map(|c| c.surface.clone()).collect::<Vec<_>>(),
            st.doc.quick_mask.as_ref().map(|c| c.surface.clone()),
        )
    };
    for case in ["mask", "alpha", "quickMask"] {
        let mut app = setup(case);
        let ctx = app.ctx().clone();
        assert!(crate::canvas::paint_target(&app).get("colors").is_none(), "{case}");
        if case == "mask" {
            opens_and_cancels(&mut app, "filter.adaptiveWideAngle", &format!("{case}: Adaptive Wide Angle"), |app| crate::wide_angle_ui::open(app, &ctx));
        } else {
            assert!(crate::wide_angle_ui::open(&mut app, &ctx).is_err(), "{case}: Adaptive Wide Angle is greyed out on a channel");
        }
        opens_and_cancels(&mut app, "filter.filterGallery", &format!("{case}: Filter Gallery"), crate::gallery_ui::open);
        open_ws(&mut app).unwrap_or_else(|e| panic!("{case}: Liquify: {e}"));
        assert_eq!(crate::distort_ui::modal_workspace(&app), Some(KEY), "{case}: Liquify");
        let stroke = stroke_with(StepTool::ForwardWarp, 30.0, &[[20.0, 24.0], [36.0, 24.0]]);
        perform(&mut app, stroke.clone());
        let cell = eng(&app).cell;
        ctl(&mut app, json!({"commit": true})).unwrap();
        let mut before = setup(case);
        let layer = before.session.active().unwrap().active_layer.unwrap();
        before.run("filter.liquify", json!({"strokes": [serde_json::to_value(engine_of(&stroke)).unwrap()], "meshSize": cell, "layer": layer.0})).unwrap();
        assert!(surfaces(&app) == surfaces(&before), "{case}: OK edits what the command without a target edits");
        assert!(surfaces(&app) != surfaces(&setup(case)), "{case}: the stroke changed something");
    }
}

#[test]
fn liquify_previews_and_warps_the_targeted_plane() {
    use crate::distort_ui::component_tests::{gray_target, plane};

    for case in ["mask", "adjustment", "alpha", "quickMask"] {
        let (mut app, params) = gray_target(case);
        let before = plane(&app, &params).clone();
        open_ws(&mut app).unwrap();
        let original = read_view(&app);
        assert!(original.iter().all(|p| p.r() == p.g() && p.g() == p.b()), "{case}: grayscale preview");
        assert!(original[0].r() < original[59].r(), "{case}: both tones are visible");
        sweep(&mut app, 35.0);
        let preview = read_view(&app);
        let moved = preview.iter().zip(&original).position(|(a, b)| a.r().abs_diff(b.r()) > 60).expect("the warp moves the edge");
        assert!(plane(&app, &params) == &before, "{case}: preview leaves the document alone");
        if case == "alpha" {
            app.run("channel.target", json!({"channel":"composite"})).unwrap();
        }
        ctl(&mut app, json!({"commit": true})).unwrap();
        assert!(!is_open(&app));
        let (x, y) = (30 + (moved % 60) as i32, 20 + (moved / 60) as i32);
        let delta = plane(&app, &params).sample_channel(x, y, 0) - before.sample_channel(x, y, 0);
        assert!(delta.abs() > 0.1 && (delta > 0.0) == (preview[moved].r() > original[moved].r()), "{case}: OK follows the previewed edge");
    }
}

/// A smart object's targeted filter mask: the workspaces open on the smart object, and Liquify's
/// OK adds a smart filter, as the filter mask doesn't take it.
#[test]
fn workspaces_open_on_a_smart_object_with_its_filter_mask_targeted() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.ui.filter_mask_target = Some(layer.0);
    app.sync_views();
    assert!(app.filter_mask_targeted());
    let ctx = app.ctx().clone();
    opens_and_cancels(&mut app, "filter.adaptiveWideAngle", "Adaptive Wide Angle", |app| crate::wide_angle_ui::open(app, &ctx));
    opens_and_cancels(&mut app, "filter.filterGallery", "Filter Gallery", crate::gallery_ui::open);
    open_ws(&mut app).unwrap();
    perform(&mut app, stroke_with(StepTool::ForwardWarp, 30.0, &[[20.0, 24.0], [36.0, 24.0]]));
    ctl(&mut app, json!({"commit": true})).unwrap();
    let st = app.session.active().unwrap();
    let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content) else { panic!("not a smart object") };
    assert_eq!(sm.smart_filters.iter().map(|f| f.command.as_str()).collect::<Vec<_>>(), ["filter.blur.gaussianBlur", photocraft_engine::distort_cmds::LIQUIFY]);
}

/// Preview off shows the image unwarped while strokes still change the field (#7905). Each opening
/// starts with it on.
#[test]
fn preview_off_shows_the_original_and_p_toggles_it() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    assert!(facts(&app)["preview"] == json!(true), "Liquify opens with Preview on");
    let mut original = {
        let d = eng(&app);
        vec![[0u8; 4]; d.proxy.w * d.proxy.h]
    };
    {
        let d = eng(&app);
        d.proxy.render(&LiquifyField::new(d.canvas, d.cell), [0, 0, d.proxy.w, d.proxy.h], &mut original);
    }
    warp_stroke(&mut app, 40.0);
    assert_ne!(eng(&app).out, original, "the warp shows");

    let r = ctl(&mut app, json!({"preview": false})).unwrap();
    assert_eq!(r["preview"], json!(false));
    assert_eq!(eng(&app).out, original, "Preview off: the image as it was");
    warp_stroke(&mut app, 30.0);
    assert_eq!(strokes(&app), 2);
    assert_eq!(eng(&app).out, original, "still unwarped while Preview is off");

    ctl(&mut app, json!({"preview": true})).unwrap();
    let d = eng(&app);
    let mut shown = vec![[0u8; 4]; d.proxy.w * d.proxy.h];
    d.proxy.render(&d.field, [0, 0, d.proxy.w, d.proxy.h], &mut shown);
    assert_eq!(d.out, shown, "Preview on: the warp of both strokes");
}

/// A forward-warp stroke across the test layer, at row `y`.
fn warp_stroke(app: &mut PhotocraftApp, y: f64) {
    perform(app, stroke_with(StepTool::ForwardWarp, 40.0, &[[35.0, y], [60.0, y]]));
}

/// The active layer's pixels over the whole document.
fn layer_pixels(app: &PhotocraftApp) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 120, 80))
}

/// With Preview off, a stroke changes the displacement field but the display stays the original
/// image (#7905).
#[test]
fn a_stroke_with_preview_off_changes_the_field_but_not_the_display() {
    let mut app = app_with_layer();
    open_ws(&mut app).unwrap();
    ctl(&mut app, json!({"preview": false})).unwrap();
    let (field_before, shown_before) = {
        let e = eng(&app);
        (e.field.clone(), e.out.clone())
    };
    assert_eq!(eng(&app).field.max_displacement(), 0.0);
    warp_stroke(&mut app, 40.0);
    let d = eng(&app);
    assert_ne!(d.field, field_before, "the stroke changes the field");
    assert!(d.field.max_displacement() > 3.0);
    assert_eq!(d.out, shown_before, "the display does not change");
}

/// OK with Preview off applies the warp: the layer ends up exactly as it does when the same stroke
/// is committed with Preview on.
#[test]
fn ok_with_preview_off_applies_the_warp() {
    let commit_with = |preview: bool| {
        let mut app = app_with_layer();
        let before = layer_pixels(&app);
        open_ws(&mut app).unwrap();
        ctl(&mut app, json!({"preview": preview})).unwrap();
        warp_stroke(&mut app, 40.0);
        let past = app.session.active().unwrap().history.past_len();
        ctl(&mut app, json!({"commit": true})).unwrap();
        assert!(!is_open(&app));
        assert_eq!(app.session.active().unwrap().history.past_len(), past + 1, "one Liquify step");
        (before, layer_pixels(&app))
    };
    let (before, unpreviewed) = commit_with(false);
    assert_ne!(unpreviewed, before, "OK with Preview off warps the layer");
    assert_eq!(unpreviewed, commit_with(true).1, "the same warp as with Preview on");
}

/// Enter in the workspace applies the warp as one Liquify step (#16664). It goes through the held
/// OK the app opens the workspace with, as the control channel's commit does; a refused apply keeps
/// the workspace open with its strokes.
#[test]
fn enter_in_the_workspace_applies_the_warp() {
    let mut app = app_with_layer();
    let before = layer_pixels(&app);
    let past = app.session.active().unwrap().history.past_len();
    open_ws(&mut app).unwrap();
    warp_stroke(&mut app, 40.0);
    crate::canvas::testing::key(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
    crate::canvas::testing::frame(&mut app);
    assert!(!is_open(&app) && app.liquify.is_none(), "the app's answer closes the workspace");
    assert_ne!(layer_pixels(&app), before, "Enter warps the layer");
    assert_eq!(app.session.active().unwrap().history.past_len(), past + 1, "one Liquify step");

    // The layer is gone by the time Enter is pressed: the workspace stays open with the stroke.
    let layer = app.session.active().unwrap().active_layer.unwrap();
    open_ws(&mut app).unwrap();
    warp_stroke(&mut app, 40.0);
    app.session.execute("layer.delete", json!({"layer": layer.0})).unwrap();
    let past = app.session.active().unwrap().history.past_len();
    crate::canvas::testing::key(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
    crate::canvas::testing::frame(&mut app);
    assert!(is_open(&app), "a refused Enter leaves the workspace open");
    assert_eq!(strokes(&app), 1, "with its stroke");
    assert_eq!(app.session.active().unwrap().history.past_len(), past);
}

/// With background jobs (the desktop app) Enter keeps the workspace open until the apply job ends: a job that
/// fails or is cancelled leaves the workspace open with its stroke, as a refused apply does.
#[test]
fn enter_with_a_background_apply_waits_for_the_job() {
    let mut app = app_with_layer();
    app.background_jobs = true;
    let before = layer_pixels(&app);
    let past = app.session.active().unwrap().history.past_len();
    open_ws(&mut app).unwrap();
    warp_stroke(&mut app, 40.0);
    crate::canvas::testing::key(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
    // A frame polls the jobs before the dialogs run, so the job started by Enter has not been reported yet.
    assert!(is_open(&app) && la(&app).applying.is_some(), "the workspace waits for the background job");
    finish_jobs(&mut app);
    crate::canvas::testing::frame(&mut app);
    assert!(!is_open(&app) && app.liquify.is_none(), "the applied job closes the workspace");
    assert_ne!(layer_pixels(&app), before, "Enter warps the layer");
    assert_eq!(app.session.active().unwrap().history.past_len(), past + 1, "one Liquify step");

    for outcome in [JobOutcome::Failed("refused".into()), JobOutcome::Cancelled] {
        open_ws(&mut app).unwrap();
        warp_stroke(&mut app, 40.0);
        crate::canvas::testing::key(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
        let job = la(&app).applying.expect("the warp runs as a background job");
        let event = JobEvent { id: job, command: "filter.liquify".into(), label: String::new(), document: None, outcome: outcome.clone(), error: None };
        on_job_event(&mut app, &event);
        crate::canvas::testing::frame(&mut app);
        assert!(is_open(&app), "{outcome:?} leaves the workspace open");
        assert_eq!(strokes(&app), 1, "{outcome:?} keeps the stroke");
        assert_eq!(la(&app).applying, None, "{outcome:?} ends the wait");
        // The real job's end no longer answers the workspace.
        finish_jobs(&mut app);
        assert!(is_open(&app), "{outcome:?}: the workspace stays open");
        crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
        crate::canvas::testing::frame(&mut app);
        assert!(!is_open(&app), "Esc closes it");
    }
}

/// Runs frames until the background jobs have ended, polling them before each frame as the app's frame does (the
/// test frame does not). No deadline of its own: the test runner's timeout catches a job that never ends.
fn finish_jobs(app: &mut PhotocraftApp) {
    let ctx = crate::canvas::testing::ctx(app);
    while app.session.has_jobs() {
        crate::jobs_ui::tick(app, &ctx);
        crate::canvas::testing::frame(app);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Counts the proxy pixels outside the selection (document x >= 60) that differ from `original`, and those inside
/// that do: the preview shows Liquify only inside the selection.
fn assert_masked_to_left_half(d: &Engine, original: &[[u8; 4]]) {
    let doc_x = |i: usize| d.proxy.bounds.x0 as f64 + ((i % d.proxy.w) as f64 + 0.5) * d.proxy.scale;
    let (mut outside, mut inside_changed) = (0, 0);
    for (i, (a, b)) in d.out.iter().zip(original).enumerate() {
        if doc_x(i) >= 60.0 {
            outside += 1;
            assert_eq!(a, b, "proxy pixel {i} (x {}) is outside the selection", doc_x(i));
        } else if a != b {
            inside_changed += 1;
        }
    }
    assert!(outside > 0 && inside_changed > 0, "outside {outside}, changed inside {inside_changed}");
}

/// The picture's region x 30..90, y 20..60 as the display reads it, one texel per document pixel.
fn read_view(app: &PhotocraftApp) -> Vec<Color32> {
    let mut image = ColorImage::filled([60, 40], Color32::TRANSPARENT);
    eng(app).read(pixel_rect(Rect::new(30, 20, 90, 60)), 1, &mut image);
    image.pixels
}

/// The same for what the display reads (`read_view`), against `before` taken before the stroke.
fn assert_view_masked(after: &[Color32], before: &[Color32]) {
    let (mut outside, mut inside_changed) = (0, 0);
    for (i, (a, b)) in after.iter().zip(before).enumerate() {
        let x = 30 + (i % 60) as i32;
        if x >= 60 {
            outside += 1;
            assert_eq!(a, b, "view pixel at x {x} is outside the selection");
        } else if a != b {
            inside_changed += 1;
        }
    }
    assert!(outside > 0 && inside_changed > 0, "view: outside {outside}, changed inside {inside_changed}");
}

/// A targeted colour channel's preview renders through its own path, and the selection applies
/// to that path too (#9541): unselected pixels stay as they were.
#[test]
fn a_targeted_channels_preview_shows_liquify_only_inside_the_selection() {
    let mut app = app_with_layer();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 80})).unwrap();
    app.run("channel.target", json!({"channel": {"color": 0}})).unwrap();
    open_ws(&mut app).unwrap();
    assert!(eng(&app).native_proxy.is_some());
    let view_before = read_view(&app);
    sweep(&mut app, 40.0);
    {
        let mut d = eng(&app);
        d.dirty = Some([0, 0, d.proxy.w, d.proxy.h]);
        d.render_dirty();
        let mut original = vec![[0u8; 4]; d.proxy.w * d.proxy.h];
        d.proxy.render(&LiquifyField::new(d.canvas, d.cell), [0, 0, d.proxy.w, d.proxy.h], &mut original);
        assert_masked_to_left_half(&d, &original);
    }
    assert_view_masked(&read_view(&app), &view_before);
}

/// #9541: with a selection, the preview shows what OK applies: unselected pixels stay as they were,
/// in the proxy and in what the display reads.
#[test]
fn the_preview_shows_liquify_only_inside_the_selection() {
    let mut app = app_with_layer();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 80})).unwrap();
    open_ws(&mut app).unwrap();
    let view_before = read_view(&app);
    sweep(&mut app, 40.0);
    {
        let d = eng(&app);
        assert!(d.field.max_displacement() > 3.0);
        let mut original = vec![[0u8; 4]; d.proxy.w * d.proxy.h];
        d.proxy.render(&LiquifyField::new(d.canvas, d.cell), [0, 0, d.proxy.w, d.proxy.h], &mut original);
        assert_masked_to_left_half(&d, &original);
    }
    assert_view_masked(&read_view(&app), &view_before);
}

/// On a smart object with a filter mask, Liquify is shown through that mask, as the engine applies
/// it (`add_smart_filter` keeps the mask), not through a different selection. Where the mask hides
/// it the placed pixels show, not the filters below the Liquify being edited.
#[test]
fn the_preview_on_a_smart_object_follows_its_filter_mask() {
    let mut app = app_with_layer();
    let ctx = app.ctx().clone();
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    // The first smart filter, run on the right half, makes that half the filter mask.
    app.session.execute("select.rect", json!({"x": 60, "y": 0, "width": 60, "height": 80})).unwrap();
    app.session.execute("filter.blur.gaussianBlur", json!({"radius": 0.5})).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 80})).unwrap();
    open_ws(&mut app).unwrap();
    sweep(&mut app, 40.0);
    // Reopened as a smart filter above the blur, it edits the blurred pixels.
    ctl(&mut app, json!({"commit": true})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    open_smart_filter(&mut app, &ctx, layer, 1).unwrap();
    sweep(&mut app, 30.0);
    let st = app.session.active().unwrap();
    let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(st.active_layer.unwrap()).map(|l| &l.content) else { panic!("not a smart object") };
    let placed = photocraft_engine::smart_cmds::render_below_filter(&st.doc, sm, 0).unwrap().unwrap();
    let d = eng(&app);
    let placed = ProxyImage::new(&placed, d.canvas, PROXY_SIDE);
    let mut original = vec![[0u8; 4]; d.proxy.w * d.proxy.h];
    placed.render(&LiquifyField::new(d.canvas, d.cell), [0, 0, d.proxy.w, d.proxy.h], &mut original);
    // Inside the mask it edits the blurred pixels: the blur alone must not count as the Liquify.
    let mut input = vec![[0u8; 4]; d.proxy.w * d.proxy.h];
    d.proxy.render(&LiquifyField::new(d.canvas, d.cell), [0, 0, d.proxy.w, d.proxy.h], &mut input);
    let doc_x = |i: usize| d.proxy.bounds.x0 as f64 + ((i % d.proxy.w) as f64 + 0.5) * d.proxy.scale;
    let (mut masked, mut shown_changed) = (0, 0);
    for (i, (a, (b, c))) in d.out.iter().zip(original.iter().zip(&input)).enumerate() {
        if doc_x(i) < 60.0 {
            masked += 1;
            assert_eq!(a, b, "proxy pixel {i} (x {}) is outside the filter mask", doc_x(i));
        } else if a != c {
            shown_changed += 1;
        }
    }
    assert!(masked > 0 && shown_changed > 0, "masked {masked}, changed inside the mask {shown_changed}");
}

/// A one-layer document filled with `rgba` in `profile` at `depth`, shown on an sRGB monitor.
fn managed_app(profile: &str, depth: u64, rgba: [f32; 4]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 120, "height": 80, "depth": depth, "background": "transparent"})).unwrap();
    app.session.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
    app.session
        .edit("fixture", |doc, active| {
            let id = active.unwrap();
            doc.layers.retain(|layer| layer.id == id);
            let bounds = doc.bounds();
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(bounds, &rgba);
            Ok(())
        })
        .unwrap();
    app.session.color_mut().settings.monitor_profile = "srgb".into();
    app.sync_views();
    app
}

/// What the canvas shows for the document's first pixel, premultiplied.
fn canvas_pixel(app: &PhotocraftApp) -> Color32 {
    let doc = &app.session.active().unwrap().doc;
    let (display, _) = crate::canvas::canvas_display(app, doc, None);
    let image = crate::canvas::display_image(display.as_deref(), &photocraft_compose::flatten(doc));
    image.pixels[0]
}

fn close_to(a: Color32, b: Color32) -> bool {
    a.to_array().iter().zip(b.to_array()).all(|(a, b)| a.abs_diff(b) <= 2)
}

/// #10847: the preview and the backdrop show a colour-managed document's pixels as the canvas
/// does, at every depth and opacity, on the layer and on a targeted colour set; they showed the
/// working values unconverted.
#[test]
fn the_preview_and_backdrop_match_the_canvas_on_a_managed_document() {
    for profile in ["srgb", "prophoto-compat", "linear-srgb"] {
        for depth in [8, 16, 32] {
            for alpha in [1.0, 0.37, 0.0] {
                for component in [false, true] {
                    let mut app = managed_app(profile, depth, [0.55, 0.35, 0.25, alpha]);
                    if component {
                        app.run("channel.target", json!({"colors": [0, 2]})).unwrap();
                    }
                    let expected = canvas_pixel(&app);
                    open_ws(&mut app).unwrap();
                    let what = format!("{profile}@{depth} alpha {alpha} component {component}");
                    assert_eq!(eng(&app).native_proxy.is_some(), component, "{what}");
                    let mut image = ColorImage::filled([120, 80], Color32::TRANSPARENT);
                    eng(&app).read(pixel_rect(Rect::new(0, 0, 120, 80)), 1, &mut image);
                    assert!(image.pixels.iter().all(|p| close_to(*p, expected)), "{what}: preview {:?} != {expected:?}", image.pixels[0]);
                    let canvas = eng(&app).canvas;
                    let backdrop = load_backdrop(&app, None, canvas).expect("a backdrop");
                    let mut image = ColorImage::filled([120, 80], Color32::TRANSPARENT);
                    backdrop.read(pixel_rect(Rect::new(0, 0, 120, 80)), 1, &mut image);
                    assert!(image.pixels.iter().all(|p| close_to(*p, expected)), "{what}: backdrop {:?} != {expected:?}", image.pixels[0]);
                }
            }
        }
    }
}

/// #10847: another monitor profile redraws the open preview through the new conversion.
#[test]
fn the_preview_follows_a_changed_monitor_profile() {
    let mut app = managed_app("prophoto-compat", 16, [0.55, 0.35, 0.25, 1.0]);
    open_ws(&mut app).unwrap();
    let before = eng(&app).out.clone();
    app.session.color_mut().settings.monitor_profile = "display-p3".into();
    let expected = canvas_pixel(&app);
    let ctx = app.ctx().clone();
    settle(&mut app, &ctx);
    let e = eng(&app);
    assert_ne!(e.out, before, "the preview was redrawn");
    let p = e.out[0];
    assert!(close_to(Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3]), expected), "{p:?} != {expected:?}");
}

/// #10847: while the workspace shows a document's samples, converting them (profile, mode or
/// depth) is refused and leaves the document and the strokes as they were; after Cancel it runs.
#[test]
fn converting_the_document_waits_until_liquify_closes() {
    let mut app = managed_app("prophoto-compat", 8, [0.55, 0.35, 0.25, 1.0]);
    open_ws(&mut app).unwrap();
    sweep(&mut app, 40.0);
    let field = eng(&app).field.clone();
    let doc = app.session.active().unwrap().doc.clone();
    for (id, params) in [("edit.convertToProfile", json!({"profile": "linear-srgb"})), ("image.mode.bits16", json!({})), ("image.mode.lab", json!({}))] {
        let err = app.session.execute(id, params).unwrap_err().to_string();
        assert!(err.contains("Close Liquify"), "{id}: {err}");
        assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "{id}: the document is untouched");
    }
    assert_eq!(eng(&app).field, field, "the strokes stay");
    ctl(&mut app, json!({"cancel": true})).unwrap();
    assert!(app.liquify.is_none());
    app.run("edit.convertToProfile", json!({"profile": "linear-srgb"})).unwrap();
    assert_ne!(app.session.active().unwrap().doc.icc_profile, doc.icc_profile);
}

#[test]
fn mapped_previews_encode_float_samples_only_in_the_dirty_region() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    let bounds = || Rect::new(0, 0, 96, 64);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    source.fill_rect(bounds(), &[4.0, 0.002, 0.25, 0.5]);
    let field = LiquifyField::new(bounds(), 8.0);
    let proxy = ProxyImage::new(&source, bounds(), 96);
    let encode = |samples: &[[f32; 4]], dest: &mut [[u8; 4]]| {
        assert_eq!(samples.len(), dest.len());
        for (p, pixel) in samples.iter().zip(dest) {
            for (value, expected) in p.iter().zip([2.0, 0.001, 0.125, 0.5]) {
                assert!((value - expected).abs() < 1e-6, "working floats must precede clipping/quantisation");
            }
            *pixel = [17, 33, 65, 128];
        }
    };
    let mut out = vec![[0; 4]; 96 * 64];
    proxy.render_mapped(&field, [10, 10, 12, 12], &mut out, encode);
    assert_eq!(out.iter().filter(|p| **p != [0; 4]).count(), 4);
    assert_eq!(out[10 * 96 + 10], [17, 33, 65, 128]);
    out.fill([0; 4]);
    assert!(ProxyImage::render_full_resolution_mapped(&source, &field, bounds(), Rect::new(10, 10, 12, 12), &mut out, &mut Vec::new(), encode));
    assert_eq!(out.iter().filter(|p| **p != [0; 4]).count(), 4);
    assert_eq!(out[10 * 96 + 10], [17, 33, 65, 128]);
}

#[test]
fn premultiplied_preview_samples_match_the_straight_canvas_display() {
    let mut session = photocraft_engine::Session::new();
    session.color_mut().settings.monitor_profile = "srgb".into();
    for profile in ["srgb", "prophoto-compat", "linear-srgb"] {
        session.execute("file.new", json!({"width": 1, "height": 1, "depth": 32})).unwrap();
        session.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
        let display = session.color().canvas_display(&session.active().unwrap().doc).unwrap();
        let pixels: Vec<[f32; 4]> = (0..517)
            .map(|i| {
                let rgb = [[0.55, 0.35, 0.25], [0.002, 0.004, 0.01], [4.0, -0.5, 0.25]][i % 3];
                let alpha = [0.0, 0.001, 0.01, 0.37, 1.0][i % 5];
                [rgb[0], rgb[1], rgb[2], alpha]
            })
            // Full transparent batches and a short tail, even with nonzero working alpha.
            .chain(std::iter::repeat_n([4.0, -0.5, 0.25, 0.0001], 512))
            .chain(std::iter::repeat_n([4.0, -0.5, 0.25, 0.37], 5))
            .collect();
        let image = display.to_rgba8(&photocraft_compose::Buffer { rect: Rect::new(0, 0, pixels.len() as i32, 1), px: pixels.clone() });
        let samples: Vec<_> = pixels.iter().map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]).collect();
        let mut out = vec![[0; 4]; samples.len()];
        display.premultiplied_rgba8(&samples, &mut out);
        for ((straight, got), pixel) in pixels.iter().zip(out).zip(image.pixels.as_chunks::<4>().0.iter()) {
            let a = pixel[3];
            let expected = [0, 1, 2].map(|k| ((u16::from(pixel[k]) * u16::from(a) + 127) / 255) as u8);
            assert_eq!(got[3], a);
            assert!(got[..3].iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1), "{profile} {straight:?}: {got:?} versus {expected:?}");
        }
    }
}

/// The mapped samplers also take float output, including HDR values, chunk tails and dirty edges
/// on the parallel row path. No texture quantisation is forced on their caller.
#[test]
fn mapped_preview_batches_preserve_float_output_and_dirty_edges() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let bounds = Rect::new(0, 0, 600, 300);
    let dirty = Rect::new(7, 5, 592, 295);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    source.fill_rect(bounds, &[4.0, -0.5, 0.002, 0.5]);
    let field = LiquifyField::new(bounds, 8.0);
    let proxy = ProxyImage::new(&source, bounds, 600);
    for detail in [false, true] {
        let mut out = vec![[-99.0; 4]; 600 * 300];
        let calls = AtomicUsize::new(0);
        let encode = |samples: &[[f32; 4]], dest: &mut [[f32; 4]]| {
            assert_eq!(samples.len(), dest.len());
            assert!(samples.len() > 1 && samples.len() <= 256);
            calls.fetch_add(1, Ordering::Relaxed);
            dest.copy_from_slice(samples);
        };
        if detail {
            assert!(ProxyImage::render_full_resolution_mapped(&source, &field, bounds, dirty, &mut out, &mut Vec::new(), encode));
        } else {
            proxy.render_mapped(&field, [7, 5, 592, 295], &mut out, encode);
        }
        assert_eq!(calls.load(Ordering::Relaxed), 3 * dirty.height() as usize);
        for (i, pixel) in out.iter().enumerate() {
            let (x, y) = ((i % 600) as i32, (i / 600) as i32);
            let expected = if x >= dirty.x0 && x < dirty.x1 && y >= dirty.y0 && y < dirty.y1 { [2.0, -0.25, 0.001, 0.5] } else { [-99.0; 4] };
            assert_eq!(*pixel, expected);
        }
    }
}

#[test]
fn liquify_opened_on_composite_pixels_ignores_a_later_single_colour_target() {
    let apply = |switch_channel| {
        let mut app = app_with_layer();
        let before = layer_pixels(&app);
        open_ws(&mut app).unwrap();
        sweep(&mut app, 35.0);
        if switch_channel {
            app.run("channel.target", json!({"channel": {"color": 0}})).unwrap();
        }
        ctl(&mut app, json!({"commit": true})).unwrap();
        assert!(!is_open(&app));
        let after = layer_pixels(&app);
        assert!(
            after.as_chunks::<4>().0.iter().zip(before.as_chunks::<4>().0).any(|(after, before)| after[2] != before[2]),
            "the warp changes blue even when red is the only channel selected at OK"
        );
        after
    };
    assert_eq!(apply(true), apply(false), "OK uses the full composite target that the workspace opened on");
}

/// Switching to another layer's mask before OK does not redirect the captured pixel edit.
#[test]
fn liquify_commits_to_original_pixels_after_switching_to_another_layers_mask() {
    let mut app = app_with_layer();
    let original = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.new.layer", json!({"name": "Other"})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.select", json!({"layer": original.0})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.ui.mask_target = false;
    let before = app.session.active().unwrap().doc.clone();

    open_ws(&mut app).unwrap();
    sweep(&mut app, 35.0);
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    app.ui.mask_target = true;
    ctl(&mut app, json!({"commit": true})).unwrap();

    let after = &app.session.active().unwrap().doc;
    assert_ne!(after.layer(original).unwrap().surface(), before.layer(original).unwrap().surface());
    assert!(after.layer(original).unwrap().mask == before.layer(original).unwrap().mask);
    assert!(after.layer(other) == before.layer(other));
    assert_eq!(app.session.active().unwrap().active_layer, Some(other));
    assert!(!is_open(&app));
}

/// Confirming Liquify through the UI (Enter / OK button, which closes the workspace directly rather
/// than through a held OK) commits the warp once and enables Filter › Last Filter (#16610).
#[test]
fn ui_confirm_commits_liquify_and_enables_last_filter() {
    let mut app = app_with_layer();
    let before = layer_pixels(&app);
    let past = app.session.active().unwrap().history.past_len();
    assert!(!crate::menus::is_enabled(&app, "filter.lastFilter"));

    // Escape cancels without applying or enabling Last Filter.
    open_ws(&mut app).unwrap();
    warp_stroke(&mut app, 40.0);
    crate::canvas::testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!is_open(&app) && app.liquify.is_none());
    assert_eq!(layer_pixels(&app), before);
    assert_eq!(app.session.active().unwrap().history.past_len(), past);
    assert!(!crate::menus::is_enabled(&app, "filter.lastFilter"));

    // Enter confirms through the workspace UI: applies once and enables Last Filter.
    open_ws(&mut app).unwrap();
    warp_stroke(&mut app, 40.0);
    crate::canvas::testing::key(&mut app, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!is_open(&app) && app.liquify.is_none());
    let after_ok = layer_pixels(&app);
    assert_ne!(after_ok, before, "UI confirm applies the warp");
    assert_eq!(app.session.active().unwrap().history.past_len(), past + 1, "one Liquify history step");
    assert!(crate::menus::is_enabled(&app, "filter.lastFilter"), "Last Filter enabled after UI confirm");

    app.run("filter.lastFilter", json!({})).unwrap();
    assert_ne!(layer_pixels(&app), after_ok, "Last Filter reapplies the Liquify warp");
    assert_eq!(app.session.active().unwrap().history.past_len(), past + 2);
}
