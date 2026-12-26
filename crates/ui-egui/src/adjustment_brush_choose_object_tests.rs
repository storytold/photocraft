//! #17619: the Adjustment Brush options bar's "Choose an object" toggle in the shell. Driven the way
//! the tool's own tests drive it: the bar through a Harness, the canvas through `tool_event`, the
//! hover through the finder's own `update`. It checks the state (default off, kept by Reset Tool and
//! across a new document, one-shot after an object), the hover tint over the object and the click
//! that applies it.

use egui::Modifiers;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerContent;
use photocraft_engine::smartselect_cmds::SmartSelectExt as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// A 200 x 160 document: a red disc (centre 100, 80, radius 45) on blue, and the Adjustment Brush
/// picked. Our own fixture, drawn in code.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Scene"})).unwrap();
    app.session
        .edit("paint", |d, a| {
            let s = d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            s.fill_rect(photocraft_geom::Rect::new(0, 0, 200, 160), &[0.2, 0.4, 0.8, 1.0]);
            for y in 0..160 {
                for x in 0..200 {
                    let (dx, dy) = (x as f32 + 0.5 - 100.0, y as f32 + 0.5 - 80.0);
                    if dx * dx + dy * dy <= 45.0 * 45.0 {
                        s.fill_rect(photocraft_geom::Rect::new(x, y, x + 1, y + 1), &[0.9, 0.2, 0.1, 1.0]);
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    pick(&mut app);
    app
}

fn pick(app: &mut PhotocraftApp) {
    app.ui.tool = Tool::AdjustmentBrush;
    crate::paint_mouse::sync_tool_brush(app);
    app.sync_views();
}

fn active(app: &PhotocraftApp) -> &photocraft_doc::Layer {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn mask_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    active(app).mask.as_ref().expect("a mask").surface.sample_channel(x, y, 0) * 255.0
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.walk().len()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// A press and release at `at`, the path a click takes.
fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: at[0], y: at[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, Modifiers::NONE);
    app.sync_views();
}

/// Hovers at `at` until the finder settles (the nested search of the scene's disc takes a few
/// seconds in a debug build, so the cap is generous).
fn hover(app: &mut PhotocraftApp, at: [f64; 2]) -> crate::object_finder::Update {
    let ctx = app.ctx().clone();
    let mut t = 100.0;
    loop {
        let u = crate::object_finder::update(app, Some(at), false, t, &ctx);
        if !u.busy || t > 1000.0 {
            return u;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        t += 0.05;
    }
}

fn bar(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 200.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

const BUTTON: &str = "Choose an object and have the adjustment applied to it";

#[test]
fn the_bar_button_toggles_without_a_history_state_and_escape_keeps_it() {
    let mut h = bar(app());
    let past = steps(h.state());
    h.get_by_label(BUTTON).click();
    h.run_steps(2);
    assert!(h.state().ui.tool_options.adjustment_brush_choose_object, "the button is enabled and toggles");
    assert_eq!(steps(h.state()), past, "turning it on records no history state and paints nothing");
    crate::canvas::testing::key(h.state_mut(), egui::Key::Escape, Modifiers::NONE);
    h.run_steps(2);
    assert!(h.state().ui.tool_options.adjustment_brush_choose_object, "Escape does not turn it off");
    h.get_by_label(BUTTON).click();
    h.run_steps(2);
    assert!(!h.state().ui.tool_options.adjustment_brush_choose_object, "and off again");
}

#[test]
fn reset_tool_keeps_the_toggle() {
    let mut options = crate::state::ToolOptions { adjustment_brush_choose_object: true, adjustment_brush_overlay: true, ..Default::default() };
    crate::tool_reset::reset_options(&mut options, Tool::AdjustmentBrush);
    assert!(options.adjustment_brush_choose_object, "Reset Tool keeps it (#17619)");
    assert!(!options.adjustment_brush_overlay, "while the Overlay checkbox does go back");
}

#[test]
fn the_hover_tints_the_object_only_while_the_toggle_is_on() {
    let mut app = app();
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_none(), "off: the finder does not run for this tool");
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let u = hover(&mut app, [100.0, 80.0]);
    let r = u.shown.expect("the disc tints while the toggle is on");
    assert!(r.at(100, 80) >= 0.5 && r.at(6, 6) < 0.5, "the object, not the whole canvas");
    // The Background holds no shape: the object on the layer above is still found.
    let bg = app.session.active().unwrap().doc.layers.iter().find(|l| l.name != "Scene").expect("Background").id;
    app.session.execute("layer.select", json!({"layer": bg.0})).unwrap();
    pick(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "found on the composite");
    assert!(hover(&mut app, [6.0, 6.0]).shown.is_none(), "plain background tints nothing");
}

#[test]
fn a_click_applies_an_object_once_and_on_the_background_changes_no_mask() {
    let mut app = app();
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let (n, past) = (layers(&app), steps(&app));
    click(&mut app, [100.0, 80.0]);
    assert_eq!((layers(&app), steps(&app)), (n + 1, past + 1), "{}", app.ui.status);
    assert!(matches!(active(&app).content, LayerContent::Adjustment(_)), "an adjustment layer of the dropdown's kind");
    let row = [40, 100, 150].map(|x| mask_at(&app, x, 80));
    assert_eq!((row[1], row[0]), (255.0, 0.0), "the object in the mask, hard-edged: {row:?}");
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "one-shot: the button turned itself off");

    // Nothing to find on the plain background.
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let (n, past) = (layers(&app), steps(&app));
    click(&mut app, [6.0, 6.0]);
    assert_eq!((layers(&app), steps(&app)), (n, past + 1), "one state, no new layer");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Adjustment Brush"));
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "and the button stays on");
    assert_eq!(mask_at(&app, 6, 6), 0.0, "no mask pixel changed");

    // With the button off the next press paints with the brush again.
    app.ui.tool_options.adjustment_brush_choose_object = false;
    let past = steps(&app);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 180.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 180.0, y: 20.0 }, Modifiers::NONE);
    app.sync_views();
    assert_eq!((layers(&app), steps(&app)), (n, past + 1), "a stroke into the same mask");
    assert!(mask_at(&app, 20, 20) > 0.0, "a dab where the stroke was");
}

#[test]
fn another_tool_keeps_its_own_finder_rule() {
    // Neighbour guard: Object Selection still needs its own Object Finder option (#4087).
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = false;
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_none(), "Object Selection is not driven by the brush toggle");
    app.ui.tool_options.object_finder = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "and its own option still works");
}

#[test]
fn object_selections_manual_refresh_survives_a_switch_to_the_brush() {
    // Neighbour guard: the brush's finder rules must not drop Object Selection's Manual Refresh
    // analysis when the user switches tools and comes back (#12857).
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = true;
    app.ui.tool_options.object_finder_mode = crate::state::ObjectFinderMode::Manual;
    crate::object_finder::refresh(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "Refresh analysed the pixels");
    pick(&mut app);
    let ctx = app.ctx().clone();
    assert!(crate::object_finder::update(&mut app, None, false, 200.0, &ctx).shown.is_none());
    app.ui.tool = Tool::ObjectSelection;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "the analysis is still there without a new Refresh");
}

#[test]
fn object_selections_manual_refresh_survives_brush_hovers() {
    // The brush's own finder, started by a hover with "Choose an object" on, must not take the
    // place of Object Selection's Manual Refresh analysis.
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = true;
    app.ui.tool_options.object_finder_mode = crate::state::ObjectFinderMode::Manual;
    crate::object_finder::refresh(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "Refresh analysed the pixels");
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "the brush finds the object with its own finder");
    app.ui.tool = Tool::ObjectSelection;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "Object Selection's analysis is back without a new Refresh");
}

#[test]
fn an_analysis_put_aside_goes_with_its_document_or_auto_refresh() {
    // Object Selection's analysis waits aside only while it can come back: an Auto Refresh finder
    // is not kept, and a Manual one goes when its document closes.
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "Auto Refresh found the object");
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    assert!(app.object_finder_kept.is_none(), "an Auto Refresh finder is not put aside");

    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder_mode = crate::state::ObjectFinderMode::Manual;
    crate::object_finder::refresh(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    assert!(app.object_finder_kept.is_some(), "the Manual analysis waits aside");
    drop(app.session.close(0));
    let ctx = app.ctx().clone();
    let _ = crate::object_finder::update(&mut app, None, false, 300.0, &ctx);
    assert!(app.object_finder_kept.is_none(), "and goes with its document");
}

#[test]
fn an_analysis_of_a_closed_document_is_not_brought_back() {
    // The pointer never leaves the canvas, so no idle pass runs between the close and the switch back.
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = true;
    app.ui.tool_options.object_finder_mode = crate::state::ObjectFinderMode::Manual;
    crate::object_finder::refresh(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    assert!(app.object_finder_kept.is_some());
    drop(app.session.close(0));
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::ObjectSelection;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_none(), "Manual Refresh waits for Refresh on the new document");
    assert!(app.object_finder.is_none() && app.object_finder_kept.is_none(), "the closed document's analysis is gone");
}

#[test]
fn closing_the_last_document_drops_the_analysis_put_aside() {
    // No document is left, so no canvas passes over the finder: closing must drop it by itself.
    let mut app = app();
    app.ui.tool = Tool::ObjectSelection;
    app.ui.tool_options.object_finder = true;
    app.ui.tool_options.object_finder_mode = crate::state::ObjectFinderMode::Manual;
    crate::object_finder::refresh(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some());
    assert!(app.object_finder_kept.is_some());
    app.run("file.close", json!({"save": false})).unwrap();
    app.sync_views();
    assert!(app.session.active().is_none());
    assert!(app.object_finder_kept.is_none(), "the closed document's analysis is gone");
}

#[test]
fn the_brushs_analysis_does_not_skip_object_selections_manual_refresh() {
    // A shortcut to Object Selection while the pointer stays on the canvas: the brush's finder is
    // not Object Selection's analysis, so Manual Refresh still waits for Refresh (#12857).
    let mut app = app();
    app.ui.tool_options.object_finder = true;
    app.ui.tool_options.object_finder_mode = crate::state::ObjectFinderMode::Manual;
    app.ui.tool_options.sample_all.object_selection = true;
    app.ui.tool_options.adjustment_brush_choose_object = true;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "the brush tints the disc");
    app.ui.tool = Tool::ObjectSelection;
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_none(), "nothing before Object Selection's own Refresh");
    crate::object_finder::refresh(&mut app);
    assert!(hover(&mut app, [100.0, 80.0]).shown.is_some(), "and its Refresh still works");
}

/// The scene's size.
const W: i32 = 400;
const H: i32 = 300;

/// #20044: a document after the issue's shapes at half its size, our own and drawn in code: a grey
/// Background and a "Scene" layer (active) of light grey with a dark blue disc holding a yellow
/// square, and an orange square with a red one over its lower right corner.
fn scene_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"color": "#b4b4b4"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Scene"})).unwrap();
    app.session
        .edit("paint", |d, a| {
            let s = d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            let mut fill = |x0, y0, x1, y1, [r, g, b]: [f32; 3]| s.fill_rect(photocraft_geom::Rect::new(x0, y0, x1, y1), &[r, g, b, 1.0]);
            fill(0, 0, W, H, [220.0 / 255.0, 220.0 / 255.0, 215.0 / 255.0]);
            for y in 90..210 {
                let dy = y as f32 + 0.5 - 150.0;
                let half = (60.0f32 * 60.0 - dy * dy).sqrt();
                fill((125.0 - half).round() as i32, y, (125.0 + half).round() as i32, y + 1, [0.12, 0.16, 0.47]);
            }
            fill(110, 130, 150, 170, [0.94, 0.82, 0.12]);
            fill(250, 100, 350, 200, [1.0, 0.647, 0.0]);
            fill(325, 175, 375, 225, [1.0, 0.0, 0.0]);
            Ok(())
        })
        .unwrap();
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    app
}

/// The pixels of the active layer's mask at least half on: their bounds, and the mask's values.
fn mask_cover(app: &PhotocraftApp) -> (photocraft_geom::Rect, Vec<bool>) {
    cover(active(app).mask.as_ref().expect("a mask"))
}

fn cover(mask: &photocraft_doc::LayerMask) -> (photocraft_geom::Rect, Vec<bool>) {
    let canvas = photocraft_geom::Rect::new(0, 0, W, H);
    let n = mask.surface.channels().max(1);
    let on: Vec<bool> = mask.surface.read_region(canvas).chunks_exact(n).map(|c| c[0] >= 0.5).collect();
    let (mut x0, mut y0, mut x1, mut y1) = (W, H, 0, 0);
    for (i, v) in on.iter().enumerate() {
        if *v {
            let (x, y) = (i as i32 % W, i as i32 / W);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    (photocraft_geom::Rect::new(x0, y0, x1, y1), on)
}

fn near(a: photocraft_geom::Rect, b: photocraft_geom::Rect, px: i32) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() <= px)
}

/// Which object a point finds is `photocraft-algo`'s (`choose_object_regions_tests`). The inner square, which counts
/// as part of the disc for this finder alone, shows that the hover and the click both run it.
#[test]
fn the_hover_tints_what_the_click_applies() {
    let mut app = scene_app();
    let at = [130.5, 150.5];
    let shown = hover(&mut app, at).shown.expect("the hover tints an object");
    assert!(shown.at(80, 150) >= 0.5 && shown.at(225, 150) < 0.5, "the whole disc {:?}", shown.bbox);
    assert_eq!(app.session.object_finder().len(), 0, "Object Selection's cache stays out of it");
    let n = layers(&app);
    click(&mut app, at);
    assert_eq!(layers(&app), n + 1, "{}", app.ui.status);
    let (bounds, on) = mask_cover(&app);
    assert!(near(bounds, shown.bbox, 2), "mask {bounds:?}, hover {:?}", shown.bbox);
    let same = on.iter().enumerate().filter(|(i, v)| **v == (shown.at(*i as i32 % W, *i as i32 / W) >= 0.5)).count();
    assert!(same * 1000 >= on.len() * 998, "{same} of {} pixels agree", on.len());
}

/// #23794 review: the disc's object covers a small transparent puncture in its inner square (the
/// hole is mostly opaque, so it is filled). Moving onto the puncture drops the tint, as entering
/// it fresh shows nothing and a click there finds nothing.
#[test]
fn moving_onto_a_transparent_puncture_inside_the_tint_drops_it() {
    let mut app = scene_app();
    let bg = app.session.active().unwrap().doc.layers.iter().find(|l| l.name != "Scene").expect("Background").id;
    app.run("layer.setProps", json!({"layer": bg.0, "visible": false})).unwrap();
    app.session
        .edit("paint", |d, a| {
            d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(120, 140, 122, 142), &[0.0, 0.0, 0.0, 0.0]);
            Ok(())
        })
        .unwrap();
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let shown = hover(&mut app, [80.5, 150.5]).shown.expect("the ring tints the disc");
    assert!(shown.at(121, 141) >= 0.5, "the tint covers the puncture {:?}", shown.bbox);
    assert!(hover(&mut app, [121.5, 141.5]).shown.is_none(), "on the puncture the tint goes");
}

#[test]
fn a_flat_composite_is_the_whole_canvas_and_hidden_layers_play_no_part() {
    let mut app = scene_app();
    let scene = active(&app).id.0;
    app.run("layer.setProps", json!({"layer": scene, "visible": false})).unwrap();
    let bg = app.session.active().unwrap().doc.layers.iter().find(|l| l.name != "Scene").expect("Background").id;
    app.session.execute("layer.select", json!({"layer": bg.0})).unwrap();
    pick(&mut app);
    let shown = hover(&mut app, [130.5, 150.5]).shown.expect("the flat grey tints");
    assert_eq!(shown.bbox, photocraft_geom::Rect::new(0, 0, W, H), "the whole canvas, not the hidden disc");
    click(&mut app, [130.5, 150.5]);
    let (bounds, on) = mask_cover(&app);
    assert_eq!(bounds, photocraft_geom::Rect::new(0, 0, W, H));
    assert!(on.iter().all(|v| *v), "white over the whole canvas");
    let st = app.session.active().unwrap();
    let order: Vec<_> = st.doc.layers.iter().map(|l| l.id).collect();
    let (new, bg_at) = (order.iter().position(|id| Some(*id) == st.active_layer).unwrap(), order.iter().position(|id| *id == bg).unwrap());
    assert_eq!(new, bg_at + 1, "the new layer sits right above the Background");
}

/// The mask of a click at `at` after `cmd`, which is undone together with the click.
fn mask_after(app: &mut PhotocraftApp, cmd: &str, params: serde_json::Value, at: [f64; 2]) -> photocraft_doc::LayerMask {
    app.run(cmd, params).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    pick(app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let n = layers(app);
    click(app, at);
    assert_eq!(layers(app), n + 1, "{cmd}: {}", app.ui.status);
    let mask = active(app).mask.clone().expect("a mask");
    for _ in 0..2 {
        app.run("edit.undo", json!({})).unwrap();
    }
    mask
}

#[test]
fn a_locked_layer_and_other_modes_find_the_object_too() {
    let mut app = app();
    let past = steps(&app);
    for (cmd, params) in
        [("layer.lockLayers", json!({"all": true})), ("image.mode.bits16", json!({})), ("image.mode.cmyk", json!({})), ("image.mode.lab", json!({}))]
    {
        let mask = mask_after(&mut app, cmd, params, [100.0, 80.0]).surface;
        let [inside, edge, outside] = [(100, 80), (60, 80), (50, 80)].map(|(x, y)| mask.sample_channel(x, y, 0));
        assert_eq!((inside, edge, outside), (1.0, 1.0, 0.0), "{cmd}: the disc, hard-edged");
        assert_eq!(steps(&app), past, "{cmd}: undone for the next setup");
    }
}

/// A 32-bit document's linear samples go through the sRGB curve before the search: without it the red square runs into
/// the orange one. In Grayscale the squares come out as greys of low contrast, which Object Selection's finder runs out over.
#[test]
fn linear_and_low_contrast_documents_give_the_same_objects() {
    let mut app = scene_app();
    let [orange, red] = [([275.5, 125.5], [250, 100, 350, 200]), ([360.5, 215.5], [325, 175, 375, 225])];
    for (cmd, (at, want), (_, other)) in [("image.mode.bits32", red, orange), ("image.mode.grayscale", orange, red)] {
        let mask = mask_after(&mut app, cmd, json!({}), at);
        let [x0, y0, x1, y1] = want;
        let bounds = cover(&mask).0;
        assert!(near(bounds, photocraft_geom::Rect::new(x0, y0, x1, y1), 4), "{cmd}: mask {bounds:?}");
        let (held, left) = ((want[0] + 10, want[3] - 10), (other[2] - 10, other[1] + 10));
        let on = |(x, y)| mask.surface.sample_channel(x, y, 0) >= 0.5;
        assert!(on(held) && !on(left), "{cmd}: one square without the other");
    }
}
