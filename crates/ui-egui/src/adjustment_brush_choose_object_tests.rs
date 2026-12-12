//! #17619: the Adjustment Brush options bar's "Choose an object" toggle in the shell. Driven the way
//! the tool's own tests drive it: the bar through a Harness, the canvas through `tool_event`, the
//! hover through the finder's own `update`. It checks the state (default off, kept by Reset Tool and
//! across a new document, one-shot after an object), the hover tint over the object and the click
//! that applies it.

use egui::Modifiers;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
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
fn the_bar_button_is_an_enabled_toggle_default_off() {
    let mut h = bar(app());
    assert!(!h.state().ui.tool_options.adjustment_brush_choose_object, "off by default");
    h.get_by_label(BUTTON).click();
    h.run_steps(2);
    assert!(h.state().ui.tool_options.adjustment_brush_choose_object, "the button is enabled and toggles");
    let node = h.query_by_label(BUTTON).expect("the button").accesskit_node();
    assert_eq!(node.role(), egui::accesskit::Role::Button, "a button with a name and its on state");
    h.get_by_label(BUTTON).click();
    h.run_steps(2);
    assert!(!h.state().ui.tool_options.adjustment_brush_choose_object, "and off again");
}

#[test]
fn reset_tool_and_a_new_document_keep_the_toggle() {
    let mut app = app();
    app.ui.tool_options.adjustment_brush_choose_object = true;
    crate::tool_reset::reset_options(&mut app.ui.tool_options, Tool::AdjustmentBrush);
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "Reset Tool keeps it (#17619)");
    assert!(!app.ui.tool_options.adjustment_brush_overlay, "while the Overlay checkbox does go back");
    app.run("file.new", json!({"width": 200, "height": 160})).unwrap();
    pick(&mut app);
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "a new document keeps it");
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
fn a_click_on_an_object_applies_it_and_turns_the_button_off() {
    let mut app = app();
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let (n, past) = (layers(&app), steps(&app));
    click(&mut app, [100.0, 80.0]);
    assert_eq!((layers(&app), steps(&app)), (n + 1, past + 1), "{}", app.ui.status);
    assert!(matches!(active(&app).content, LayerContent::Adjustment(_)), "an adjustment layer of the dropdown's kind");
    let row = [40, 100, 150].map(|x| mask_at(&app, x, 80));
    assert_eq!((row[1], row[0]), (255.0, 0.0), "the object in the mask, hard-edged: {row:?}");
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "one-shot: the button turned itself off");
    // The next press paints with the brush again.
    let past = steps(&app);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 180.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 180.0, y: 20.0 }, Modifiers::NONE);
    app.sync_views();
    assert_eq!(steps(&app), past + 1, "a stroke into the same mask");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Adjustment Brush"));
}

#[test]
fn a_click_on_the_background_keeps_the_button_on_and_paints_no_mask() {
    let mut app = app();
    app.ui.tool_options.adjustment_brush_choose_object = true;
    click(&mut app, [100.0, 80.0]);
    assert!(!app.ui.tool_options.adjustment_brush_choose_object, "the object applied and the button went off");
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let (n, past) = (layers(&app), steps(&app));
    click(&mut app, [6.0, 6.0]);
    assert_eq!((layers(&app), steps(&app)), (n, past + 1), "one state, no new layer");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Adjustment Brush"));
    assert!(app.ui.tool_options.adjustment_brush_choose_object, "and the button stays on");
    assert_eq!(mask_at(&app, 6, 6), 0.0, "no mask pixel changed");
}

#[test]
fn turning_it_on_costs_no_history_state_and_escape_keeps_it() {
    let mut h = bar(app());
    let past = steps(h.state());
    h.get_by_label(BUTTON).click();
    h.run_steps(2);
    assert!(h.state().ui.tool_options.adjustment_brush_choose_object, "the bar turns it on");
    assert_eq!(steps(h.state()), past, "turning it on records no history state and paints nothing");
    crate::canvas::testing::key(h.state_mut(), egui::Key::Escape, Modifiers::NONE);
    h.run_steps(2);
    assert!(h.state().ui.tool_options.adjustment_brush_choose_object, "Escape does not turn it off");
}

/// The pointer the canvas asked the tool host for after hovering at (100, 150).
fn canvas_cursor(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Option<craft::behavior::Cursor> {
    crate::guide_cursor_tests::hover(h, 100.0, 150.0, Modifiers::NONE);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

#[test]
fn the_toggle_on_gives_object_selections_pointer() {
    let mut h = crate::guide_cursor_tests::harness(Tool::AdjustmentBrush);
    let tip = canvas_cursor(&mut h);
    assert!(tip.is_some(), "off: the tool's own brush-tip cursor");
    h.state_mut().ui.tool_options.adjustment_brush_choose_object = true;
    let wanted = Some(craft::behavior::Cursor::Painted(craft::behavior::PaintedCursor::strokes(crate::canvas::cursor_policy::object_selection_rings())));
    assert_eq!(canvas_cursor(&mut h), wanted, "on: the crosshair with the small dotted square at its lower right");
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

/// #20044: an 800 x 600 document after the issue's shapes, our own and drawn in code: a grey
/// Background and a "Scene" layer (active) of light grey with a dark blue disc holding a yellow
/// square, an orange square with a red one over its lower right corner, and a strip of mono
/// Gaussian noise at y 480..600.
fn scene_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let canvas = photocraft_geom::Rect::new(0, 0, 800, 600);
    app.session
        .edit("paint", |d, a| {
            d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(canvas, &[180.0 / 255.0, 180.0 / 255.0, 180.0 / 255.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.new.layer", json!({"name": "Scene"})).unwrap();
    let mut rng = photocraft_algo::segment::Rng::new(20044);
    let light = [220.0 / 255.0, 220.0 / 255.0, 215.0 / 255.0];
    let mut px = Vec::with_capacity(800 * 600);
    for y in 0..600 {
        for x in 0..800 {
            let (dx, dy) = (x as f32 + 0.5 - 250.0, y as f32 + 0.5 - 300.0);
            let rgb = if y >= 480 {
                let n = rng.normal() * 0.16;
                light.map(|c: f32| (c + n).clamp(0.0, 1.0))
            } else if (220..300).contains(&x) && (260..340).contains(&y) {
                [0.94, 0.82, 0.12]
            } else if dx * dx + dy * dy <= 120.0 * 120.0 {
                [0.12, 0.16, 0.47]
            } else if (650..750).contains(&x) && (350..450).contains(&y) {
                [1.0, 0.0, 0.0]
            } else if (500..700).contains(&x) && (200..400).contains(&y) {
                [1.0, 0.647, 0.0]
            } else {
                light
            };
            px.push([rgb[0], rgb[1], rgb[2], 1.0]);
        }
    }
    app.session
        .edit("paint", |d, a| {
            let s = d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
            let n = s.channels();
            let data: Vec<f32> = px.iter().flat_map(|p| p[..n].to_vec()).collect();
            s.write_region(canvas, &data);
            Ok(())
        })
        .unwrap();
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    app
}

/// The pixels of the active layer's mask at least half on: their bounds, and the mask's values.
fn mask_cover(app: &PhotocraftApp) -> (photocraft_geom::Rect, Vec<bool>) {
    let mask = active(app).mask.as_ref().expect("a mask");
    let canvas = photocraft_geom::Rect::new(0, 0, 800, 600);
    let n = mask.surface.channels().max(1);
    let on: Vec<bool> = mask.surface.read_region(canvas).chunks_exact(n).map(|c| c[0] >= 0.5).collect();
    let (mut x0, mut y0, mut x1, mut y1) = (800, 600, 0, 0);
    for (i, v) in on.iter().enumerate() {
        if *v {
            let (x, y) = ((i % 800) as i32, (i / 800) as i32);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    (photocraft_geom::Rect::new(x0, y0, x1, y1), on)
}

fn near(a: photocraft_geom::Rect, b: photocraft_geom::Rect, px: i32) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() <= px)
}

/// One of the scene's objects: its name, where to point, a pixel it must hold and one it must not.
type Object = (&'static str, [f64; 2], (i32, i32), (i32, i32));

/// The scene's objects.
const OBJECTS: [Object; 5] = [
    ("inner square", [260.5, 300.5], (160, 300), (450, 300)),
    ("ring", [160.5, 300.5], (260, 300), (450, 300)),
    ("red square", [720.5, 430.5], (660, 360), (550, 250)),
    ("orange square", [550.5, 250.5], (690, 210), (680, 380)),
    ("noise strip", [400.5, 540.5], (10, 590), (400, 440)),
];

#[test]
fn the_hover_tints_what_the_click_applies() {
    for (what, at, held, left) in OBJECTS {
        let mut app = scene_app();
        let shown = hover(&mut app, at).shown.unwrap_or_else(|| panic!("{what}: the hover tints an object"));
        assert!(shown.at(held.0, held.1) >= 0.5 && shown.at(left.0, left.1) < 0.5, "{what}: the hover's object {:?}", shown.bbox);
        assert_eq!(app.session.object_finder().len(), 0, "{what}: Object Selection's cache stays out of it");
        let n = layers(&app);
        click(&mut app, at);
        assert_eq!(layers(&app), n + 1, "{what}: {}", app.ui.status);
        let (bounds, on) = mask_cover(&app);
        assert!(near(bounds, shown.bbox, 2), "{what}: mask {bounds:?}, hover {:?}", shown.bbox);
        let (mut same, mut all) = (0usize, 0usize);
        for y in (0..600).step_by(3) {
            for x in (0..800).step_by(3) {
                all += 1;
                same += usize::from(on[y * 800 + x] == (shown.at(x as i32, y as i32) >= 0.5));
            }
        }
        assert!(same * 1000 >= all * 998, "{what}: {same} of {all} sampled pixels agree");
    }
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
            d.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(240, 280, 244, 284), &[0.0, 0.0, 0.0, 0.0]);
            Ok(())
        })
        .unwrap();
    pick(&mut app);
    app.ui.tool_options.adjustment_brush_choose_object = true;
    let shown = hover(&mut app, [160.5, 300.5]).shown.expect("the ring tints the disc");
    assert!(shown.at(241, 281) >= 0.5, "the tint covers the puncture {:?}", shown.bbox);
    assert!(hover(&mut app, [241.5, 281.5]).shown.is_none(), "on the puncture the tint goes");
}

#[test]
fn a_flat_composite_is_the_whole_canvas_and_hidden_layers_play_no_part() {
    let mut app = scene_app();
    let scene = active(&app).id.0;
    app.run("layer.setProps", json!({"layer": scene, "visible": false})).unwrap();
    let bg = app.session.active().unwrap().doc.layers.iter().find(|l| l.name != "Scene").expect("Background").id;
    app.session.execute("layer.select", json!({"layer": bg.0})).unwrap();
    pick(&mut app);
    let shown = hover(&mut app, [260.5, 300.5]).shown.expect("the flat grey tints");
    assert_eq!(shown.bbox, photocraft_geom::Rect::new(0, 0, 800, 600), "the whole canvas, not the hidden disc");
    click(&mut app, [260.5, 300.5]);
    let (bounds, on) = mask_cover(&app);
    assert_eq!(bounds, photocraft_geom::Rect::new(0, 0, 800, 600));
    assert!(on.iter().all(|v| *v), "white over the whole canvas");
    let st = app.session.active().unwrap();
    let order: Vec<_> = st.doc.layers.iter().map(|l| l.id).collect();
    let (new, bg_at) = (order.iter().position(|id| Some(*id) == st.active_layer).unwrap(), order.iter().position(|id| *id == bg).unwrap());
    assert_eq!(new, bg_at + 1, "the new layer sits right above the Background");
}

#[test]
fn a_locked_layer_and_other_modes_give_the_same_objects() {
    let setups: [(&str, &str, serde_json::Value); 6] = [
        ("locked", "layer.lockLayers", json!({"all": true})),
        ("16-bit", "image.mode.bits16", json!({})),
        ("32-bit", "image.mode.bits32", json!({})),
        ("Grayscale", "image.mode.grayscale", json!({})),
        ("CMYK", "image.mode.cmyk", json!({})),
        ("Lab", "image.mode.lab", json!({})),
    ];
    for (setup, cmd, params) in setups {
        // In Grayscale the red and orange squares come out as greys of low contrast, which Object
        // Selection's finder runs out over; "Choose an object" finds them all the same.
        for (what, at, held, left) in [OBJECTS[0], OBJECTS[2], OBJECTS[3]] {
            let mut app = scene_app();
            app.run(cmd, params.clone()).unwrap_or_else(|e| panic!("{setup}: {e}"));
            pick(&mut app);
            app.ui.tool_options.adjustment_brush_choose_object = true;
            let n = layers(&app);
            click(&mut app, at);
            assert_eq!(layers(&app), n + 1, "{setup}, {what}: {}", app.ui.status);
            let (bounds, on) = mask_cover(&app);
            let px = |p: (i32, i32)| on[p.1 as usize * 800 + p.0 as usize];
            assert!(px(held) && !px(left), "{setup}, {what}: mask {bounds:?}");
            let want = match what {
                "red square" => photocraft_geom::Rect::new(650, 350, 750, 450),
                "orange square" => photocraft_geom::Rect::new(500, 200, 700, 400),
                _ => photocraft_geom::Rect::new(130, 180, 370, 420),
            };
            assert!(near(bounds, want, 4), "{setup}, {what}: mask {bounds:?}");
        }
    }
}
