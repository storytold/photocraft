//! #13279: the Path Selection options bar shows Align Edges, the Path Options gear and Constrain
//! Path Dragging, in that order. Align Edges is greyed with nothing selected and with a saved
//! path targeted, enabled with a shape layer selected, and with it on a Path Selection move leaves
//! the shape's edges on whole pixels. Constrain Path Dragging is off by default, Reset Tool clears
//! it, `ui.inspect` lists it and a tool preset neither stores nor applies it. The gear edits the Path Options the path overlay draws with.

use egui::Modifiers;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::control::{ControlRequest, Reply, handle};
use crate::state::{Tool, ToolOptions};

const ALIGN: &str = "Align Edges";
const GEAR: &str = "Path Options";
const CONSTRAIN: &str = "Constrain Path Dragging";

/// The options bar's node labelled `label`: the topmost one (the Properties panel can list another).
fn bar_node<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap_or_else(|| panic!("no {label}"))
}

/// The app on a 200 × 100 document with Path Selection, nothing selected.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1800.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(6);
    h.state_mut().ui.tool = Tool::PathSelection;
    h.run_steps(4);
    h
}

/// A rectangle shape layer at fractional coordinates (10.3, 10.6, 30 × 20) with Align Edges `aligned`.
fn shape(app: &mut PhotocraftApp, aligned: bool) -> LayerId {
    let r = app.run("shape.create", json!({"kind": "rect", "rect": [10.3, 10.6, 30, 20], "fill": "#2050c0", "useAlignedRendering": aligned})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

fn bounds(app: &PhotocraftApp, id: LayerId) -> (f64, f64, f64, f64) {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.path.control_bounds().unwrap(),
        other => panic!("not a shape layer: {other:?}"),
    }
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::NONE);
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _) = ControlRequest::new(method, params);
    let Reply::Done(result) = handle(app, &ctx, &request) else { panic!("{method} did not reply immediately") };
    result
}

#[test]
fn the_bar_shows_the_three_controls_in_order() {
    let h = harness();
    let align = bar_node(&h, ALIGN).rect();
    let gear = h.get_by_label(GEAR).rect();
    let constrain = h.get_by_label(CONSTRAIN).rect();
    assert!(align.right() <= gear.left() && gear.right() <= constrain.left(), "Align Edges {align:?}, gear {gear:?}, Constrain {constrain:?}");
    assert!((align.center().y - constrain.center().y).abs() < 4.0, "on one row");
}

#[test]
fn align_edges_greys_with_nothing_or_a_saved_path_selected() {
    let mut h = harness();
    let node = bar_node(&h, ALIGN);
    assert!(node.accesskit_node().is_disabled(), "greyed with nothing selected");
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::True), "with a checked look");

    shape(h.state_mut(), false);
    h.run_steps(4);
    let node = bar_node(&h, ALIGN);
    assert!(!node.accesskit_node().is_disabled(), "enabled with a live shape selected");
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::False), "showing the shape's own flag");

    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 30], [150, 30], [150, 80], [100, 80]]}]});
    h.state_mut().run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    h.state_mut().ui.selected_path = Some("Path 1".into());
    h.run_steps(4);
    assert!(bar_node(&h, ALIGN).accesskit_node().is_disabled(), "greyed with a saved path's subpaths targeted");
}

#[test]
fn clicking_align_edges_sets_the_selected_shapes_flag() {
    let mut h = harness();
    let id = shape(h.state_mut(), false);
    h.run_steps(4);
    bar_node(&h, ALIGN).click();
    h.run_steps(4);
    let st = h.state().session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(id).unwrap().content else { panic!("a shape layer") };
    assert!(sh.use_aligned_rendering, "the shape layer's Align Edges is on");
}

#[test]
fn a_move_with_align_edges_on_lands_on_whole_pixels() {
    for (aligned, want) in [(true, (13.0, 13.0, 43.0, 33.0)), (false, (13.3, 12.6, 43.3, 32.6))] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.ui.tool = Tool::PathSelection;
        let id = shape(&mut app, aligned);
        drag(&mut app, [20.0, 20.0], [23.0, 22.0]);
        let got = bounds(&app, id);
        for (g, w) in [got.0, got.1, got.2, got.3].into_iter().zip([want.0, want.1, want.2, want.3]) {
            assert!((g - w).abs() < 1e-9, "Align Edges {aligned}: {got:?}, want {want:?}");
        }
    }
}

/// Align Edges snaps what the shape paints, the stroke's outer edge included, as the renderer does: a 1 px drag of a
/// rectangle at (10.5, 11.5) with a 1.5 px outside stroke (painted from (9, 10)) moves it 1 px, not 1.5, and leaves y
/// alone (CodeRabbit on #22806).
#[test]
fn a_move_with_align_edges_snaps_the_painted_edge() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    let r = app
        .run(
            "shape.create",
            json!({"kind": "rect", "rect": [10.5, 11.5, 30, 20], "fill": "#2050c0", "useAlignedRendering": true,
                "stroke": {"color": "#000000", "width": 1.5, "align": "outside"}}),
        )
        .unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    drag(&mut app, [20.0, 20.0], [21.0, 20.0]);
    let got = bounds(&app, id);
    assert!((got.0 - 11.5).abs() < 1e-6 && (got.1 - 11.5).abs() < 1e-6, "the path moves 1 px: {got:?}");
}

/// A drag too short to round to a pixel (0.3, 0.3) leaves an Align Edges shape where it is (CodeRabbit on #22806), with no
/// History step.
#[test]
fn a_drag_that_rounds_to_nothing_leaves_an_aligned_shape_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    let r = app.run("shape.create", json!({"kind": "rect", "rect": [10.4, 20.4, 30, 20], "fill": "#2050c0", "useAlignedRendering": true})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let before = steps(&app);
    drag(&mut app, [20.0, 30.0], [20.3, 30.3]);
    assert_eq!(steps(&app), before, "no History step");
    let got = bounds(&app, id);
    assert!((got.0 - 10.4).abs() < 1e-9 && (got.1 - 20.4).abs() < 1e-9, "the shape stays: {got:?}");
}

/// The renderer doesn't align an inverted path (`align_edges::aligned_path`), so a drag of an inverted Align Edges shape
/// keeps the pointer's travel (local CodeRabbit on #22806).
#[test]
fn a_move_of_an_inverted_aligned_shape_keeps_the_drag() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    let square = [[10.25, 20.25], [40.25, 20.25], [40.25, 40.25], [10.25, 40.25]];
    let path = json!({"subpaths": [{"closed": true, "knots": square}], "inverted": true});
    let r = app.run("shape.create", json!({"kind": "path", "path": path, "fill": "#2050c0", "useAlignedRendering": true})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    drag(&mut app, [20.0, 30.0], [21.0, 30.0]);
    let got = bounds(&app, id);
    assert!((got.0 - 11.25).abs() < 1e-9 && (got.1 - 20.25).abs() < 1e-9, "the shape moves 1 px right only: {got:?}");
}

/// An Align Edges shape that paints nothing (no fill, no stroke) isn't aligned by the renderer
/// (`align_edges::aligned_path`), so a drag keeps the pointer's travel, as for an inverted path (#22806 review).
#[test]
fn a_move_of_an_aligned_shape_that_paints_nothing_keeps_the_drag() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    let r = app.run("shape.create", json!({"kind": "rect", "rect": [10.25, 20.25, 30, 20], "fill": "#2050c0", "useAlignedRendering": true})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.session
        .edit("Paint nothing", |doc, _| {
            let LayerContent::Shape(sh) = &mut doc.layer_mut(id).unwrap().content else { panic!("a shape layer") };
            sh.fill = None;
            sh.stroke = None;
            Ok(())
        })
        .unwrap();
    drag(&mut app, [20.0, 30.0], [21.0, 30.0]);
    let got = bounds(&app, id);
    assert!((got.0 - 11.25).abs() < 1e-9 && (got.1 - 20.25).abs() < 1e-9, "the shape moves 1 px right only: {got:?}");
}

/// With a raster layer active and nothing targeted, the readout shows the aligned distance of the shape the release
/// picks and moves.
#[test]
fn the_drag_readout_aligns_the_shape_the_release_picks() {
    use craft::ui::runtime::env::{Env, UnitKind};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    let background = app.session.active().unwrap().doc.layers[0].id;
    let id = shape(&mut app, true);
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.0, pressure: 1.0 }, Modifiers::NONE);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 22.0, pressure: 1.0 }, Modifiers::NONE);
    let readout = response.readout.expect("the picked shape requests a readout");
    let units = Env::of_root(app.ctx()).units();
    let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
    assert_eq!(values, [2.7, 2.4].map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec());
    tool_event(&mut app, ToolEvent::Up { x: 23.0, y: 22.0 }, Modifiers::NONE);
    let got = bounds(&app, id);
    assert!((got.0 - 13.0).abs() < 1e-9 && (got.1 - 13.0).abs() < 1e-9, "the release moves it the same: {got:?}");
}

/// With Select: Active Layers the readout aligns the selected shape the release picks, not an unselected one above it.
#[test]
fn the_drag_readout_aligns_the_selected_shape_with_active_layers() {
    use craft::ui::runtime::env::{Env, UnitKind};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    app.ui.tool_options.path_select_all_layers = false;
    let background = app.session.active().unwrap().doc.layers[0].id;
    let id = shape(&mut app, true);
    app.run("shape.create", json!({"kind": "rect", "rect": [10.1, 10.2, 30, 20], "fill": "#20c050", "useAlignedRendering": true})).unwrap();
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer, Some(background));
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.0, pressure: 1.0 }, Modifiers::NONE);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 22.0, pressure: 1.0 }, Modifiers::NONE);
    let readout = response.readout.expect("the selected shape requests a readout");
    let units = Env::of_root(app.ctx()).units();
    let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
    assert_eq!(values, [2.7, 2.4].map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec());
}

/// A component selection left on another shape layer doesn't stop the targeted shape's whole move from snapping. A
/// Shift press off every component keeps that selection, and the drag still moves the targeted shape.
#[test]
fn a_component_selected_on_another_shape_keeps_align_edges() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    let r = app.run("shape.create", json!({"kind": "rect", "rect": [100, 10, 20, 20], "fill": "#c02050"})).unwrap();
    let other = LayerId(r["layer"].as_u64().unwrap());
    app.run("shape.create", json!({"kind": "rect", "rect": [150, 10, 20, 20], "addTo": other.0})).unwrap();
    let id = shape(&mut app, true);
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    crate::path_components::press(&mut app, [110.0, 10.0], false);
    app.run("layer.select", json!({"layer": id.0})).unwrap();
    let shift = Modifiers::SHIFT;
    tool_event(&mut app, ToolEvent::Down { x: 5.0, y: 60.0, pressure: 1.0 }, shift);
    tool_event(&mut app, ToolEvent::Move { x: 6.5, y: 60.0, pressure: 1.0 }, shift);
    tool_event(&mut app, ToolEvent::Move { x: 8.0, y: 60.0, pressure: 1.0 }, shift);
    let (r, path, heads) = crate::path_components::selected(&app).expect("the other shape keeps one component selected");
    assert_eq!(r, crate::direct_select::PathRef::Layer(other.0));
    assert!(heads.len() < path.components().len());
    tool_event(&mut app, ToolEvent::Up { x: 8.0, y: 60.0 }, shift);
    let got = bounds(&app, id);
    assert!((got.0 - 13.0).abs() < 1e-9 && (got.1 - 11.0).abs() < 1e-9, "{got:?}");
}

#[test]
fn constrain_path_dragging_is_off_by_default_and_reset_tool_clears_it() {
    assert!(!ToolOptions::default().path_constrain_dragging, "off by default");
    let mut h = harness();
    assert_eq!(h.get_by_label(CONSTRAIN).accesskit_node().toggled(), Some(Toggled::False));
    h.get_by_label(CONSTRAIN).click();
    h.run_steps(4);
    assert!(h.state().ui.tool_options.path_constrain_dragging, "clicking turns it on");
    let inspected = call(h.state_mut(), "ui.inspect", json!({}));
    assert_eq!(inspected["result"]["toolOptions"]["path_constrain_dragging"], json!(true), "ui.inspect lists it");
    crate::menus::invoke(h.state_mut(), &egui::Context::default(), crate::tool_reset::RESET, json!({})).unwrap();
    assert!(!h.state().ui.tool_options.path_constrain_dragging, "Reset Tool clears it");
    let inspected = call(h.state_mut(), "ui.inspect", json!({}));
    assert_eq!(inspected["result"]["toolOptions"]["path_constrain_dragging"], json!(false));
}

/// The gear is the Pen's Path Options gear: the same settings (`path_options`) the path overlay
/// draws with, at their defaults (the theme's line and colour) until changed.
#[test]
fn the_gear_edits_the_pens_path_options() {
    let h = harness();
    let gear = bar_node(&h, GEAR);
    assert!(!gear.accesskit_node().is_disabled(), "the gear is enabled");
    let o = &h.state().ui.tool_options.path_options;
    assert_eq!((o.thickness, o.color), (None, None), "the default thickness and colour");
}

/// The Thickness field of the open Path Options popover, if it is open.
fn thickness_field(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<egui::Rect> {
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|node| node.accesskit_node().label().as_deref().is_some_and(|name| name.trim_end_matches(':') == "Thickness"))
        .map(|node| node.rect())
}

/// A click on the gear opens Path Options, an edit there lands in the `path_options` the overlay
/// draws with, and a second click closes it.
#[test]
fn clicking_the_gear_opens_path_options_and_its_edits_land() {
    let mut h = harness();
    assert!(thickness_field(&h).is_none(), "closed at first");
    bar_node(&h, GEAR).click();
    h.run_steps(4);
    assert!(thickness_field(&h).is_some(), "the gear opens Path Options");
    h.query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|node| node.accesskit_node().label().as_deref().is_some_and(|name| name.trim_end_matches(':') == "Thickness"))
        .expect("the Thickness field")
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("3".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(h.state().ui.tool_options.path_options.thickness, Some(3.0), "the typed thickness is stored");
    bar_node(&h, GEAR).click();
    h.run_steps(4);
    assert!(thickness_field(&h).is_none(), "a second click closes it");
}

/// The drag preview shows the shape where the release will put it, on whole pixels.
#[test]
fn the_drag_preview_lands_where_the_release_does() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    let id = shape(&mut app, true);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 23.0, y: 22.0, pressure: 1.0 }, Modifiers::NONE);
    let doc = app.session.active().unwrap().doc.id;
    let shown = super::vector_ui::overlay::overlay_paths(&app, doc);
    let (_, path, _) = shown.iter().find(|(r, ..)| *r == crate::direct_select::PathRef::Layer(id.0)).expect("the shape's outline shows");
    let anchors = || path.subpaths.iter().flat_map(|s| s.knots.iter()).map(|k| k.anchor);
    let (x0, y0) = (anchors().map(|p| p.x).fold(f64::MAX, f64::min), anchors().map(|p| p.y).fold(f64::MAX, f64::min));
    assert!((x0 - 13.0).abs() < 1e-9 && (y0 - 13.0).abs() < 1e-9, "the preview starts at ({x0}, {y0})");
}

/// The drag readout shows the distance the release will move the shape, Align Edges included.
#[test]
fn the_drag_readout_shows_the_aligned_offset() {
    use craft::ui::runtime::env::{Env, UnitKind};
    for (aligned, expected) in [(true, [2.7, 2.4]), (false, [3.0, 2.0])] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
        app.ui.tool = Tool::PathSelection;
        app.ui.extras.snap = false;
        shape(&mut app, aligned);
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.0, pressure: 1.0 }, Modifiers::NONE);
        let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 22.0, pressure: 1.0 }, Modifiers::NONE);
        let readout = response.readout.expect("the moved shape requests a readout");
        let units = Env::of_root(app.ctx()).units();
        let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
        assert_eq!(values, expected.map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec(), "Align Edges {aligned}");
    }
}

/// An Alt-drag copies the component by the pointer's travel (#13280), so its readout shows that, not the Align Edges
/// distance of a move, and the copy lands there (local CodeRabbit on the main merge).
#[test]
fn an_alt_drag_readout_shows_the_distance_the_copy_moves() {
    use craft::ui::runtime::env::{Env, UnitKind};
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    let id = shape(&mut app, true);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, alt);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.0, pressure: 1.0 }, alt);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 22.0, pressure: 1.0 }, alt);
    let readout = response.readout.expect("the copied shape requests a readout");
    let units = Env::of_root(app.ctx()).units();
    let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
    assert_eq!(values, [3.0, 2.0].map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec());
    tool_event(&mut app, ToolEvent::Up { x: 23.0, y: 22.0 }, alt);
    let LayerContent::Shape(sh) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a shape") };
    assert_eq!(sh.path.subpaths.len(), 2, "the Alt-drag copied the rectangle");
    let copy = sh.path.subpaths[1].knots.iter().map(|k| k.anchor.x).fold(f64::INFINITY, f64::min);
    assert!((copy - 13.3).abs() < 1e-9, "the copy moved 3 px: {copy}");
}

/// An Alt-drag over a locked shape copies nothing on release, so it shows no copy distance either (CodeRabbit on
/// #22421).
#[test]
fn an_alt_drag_over_a_locked_shape_shows_no_copy_distance() {
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    let background = app.session.active().unwrap().doc.layers[0].id;
    let id = shape(&mut app, true);
    app.run("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, alt);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.0, pressure: 1.0 }, alt);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 22.0, pressure: 1.0 }, alt);
    assert!(response.readout.is_none_or(|r| r.rows.is_empty()), "a locked shape shows no copy distance");
    tool_event(&mut app, ToolEvent::Up { x: 23.0, y: 22.0 }, alt);
    let LayerContent::Shape(sh) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a shape") };
    assert_eq!(sh.path.subpaths.len(), 1, "the locked shape was not copied");
}

/// An Alt-drag pressed in a rounded rectangle's corner, inside its bounds but off its outline, picks the shape but
/// copies no component: the release moves the shape by the Align Edges distance, and the readout shows that one
/// (CodeRabbit on #22421).
#[test]
fn an_alt_drag_off_the_component_shows_the_move_distance() {
    use craft::ui::runtime::env::{Env, UnitKind};
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    let background = app.session.active().unwrap().doc.layers[0].id;
    let r = app
        .run("shape.create", json!({"kind": "roundedRect", "rect": [10.3, 10.6, 80, 60], "radii": 20, "fill": "#2050c0", "useAlignedRendering": true}))
        .unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    tool_event(&mut app, ToolEvent::Down { x: 11.0, y: 11.5, pressure: 1.0 }, alt);
    tool_event(&mut app, ToolEvent::Move { x: 12.5, y: 12.5, pressure: 1.0 }, alt);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 14.0, y: 13.5, pressure: 1.0 }, alt);
    let readout = response.readout.expect("the picked shape requests a readout");
    let units = Env::of_root(app.ctx()).units();
    let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
    assert_eq!(values, [2.7, 2.4].map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec());
    tool_event(&mut app, ToolEvent::Up { x: 14.0, y: 13.5 }, alt);
    let LayerContent::Shape(sh) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a shape") };
    assert_eq!(sh.path.subpaths.len(), 1, "the press off the outline copied nothing");
    let got = bounds(&app, id);
    assert!((got.0 - 13.0).abs() < 1e-9 && (got.1 - 13.0).abs() < 1e-9, "the release moved it as the readout says: {got:?}");
}

/// Constrain Path Dragging is not part of a Path Selection tool preset, as in the reference
/// application: + doesn't store it, and choosing a preset that holds it leaves the checkbox alone.
#[test]
fn a_tool_preset_neither_stores_nor_applies_constrain_path_dragging() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.tool_options.path_constrain_dragging = true;
    let params = crate::preset_panels::tool_presets::new_params(&app, Tool::PathSelection);
    assert!(params["options"]["toolOptions"].get("path_constrain_dragging").is_none(), "+ doesn't store it: {params}");
    let preset = json!({"name": "Constrained", "tool": Tool::PathSelection.id(), "options": {"toolOptions": {"path_constrain_dragging": true}}});
    app.run("tool.presets.new", preset).unwrap();
    app.ui.tool_options.path_constrain_dragging = false;
    crate::preset_panels::tool_presets::select(&mut app, "Constrained");
    assert!(!app.ui.tool_options.path_constrain_dragging, "choosing a preset that holds it leaves it off");
}

/// ⇧ pressed during the drag locks the move to the horizontal axis (#13285): Align Edges then snaps the moving axis
/// only, and the locked axis keeps its exact offset, so the shape at (10.3, 10.6) moves to (13, 10.6) and not down to
/// (13, 11). The live outline, the readout and the release agree.
#[test]
fn a_shift_locked_move_aligns_only_the_moving_axis() {
    use craft::ui::runtime::env::{Env, UnitKind};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    let id = shape(&mut app, true);
    // Select the shape's component first: only a drag that starts on a selected component locks.
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 20.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 20.5, pressure: 1.0 }, Modifiers::NONE);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 21.0, pressure: 1.0 }, Modifiers::SHIFT);
    let readout = response.readout.expect("the moved shape requests a readout");
    let units = Env::of_root(app.ctx()).units();
    let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
    assert_eq!(values, [2.7, 0.0].map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec(), "the readout");
    let doc = app.session.active().unwrap().doc.id;
    let shown = super::vector_ui::overlay::overlay_paths(&app, doc);
    let (_, path, _) = shown.iter().find(|(r, ..)| *r == crate::direct_select::PathRef::Layer(id.0)).expect("the shape's outline shows");
    let anchors = || path.subpaths.iter().flat_map(|s| s.knots.iter()).map(|k| k.anchor);
    let (x0, y0) = (anchors().map(|p| p.x).fold(f64::MAX, f64::min), anchors().map(|p| p.y).fold(f64::MAX, f64::min));
    assert!((x0 - 13.0).abs() < 1e-9 && (y0 - 10.6).abs() < 1e-9, "the preview starts at ({x0}, {y0})");
    tool_event(&mut app, ToolEvent::Up { x: 23.0, y: 21.0 }, Modifiers::SHIFT);
    let got = bounds(&app, id);
    assert!((got.0 - 13.0).abs() < 1e-9 && (got.1 - 10.6).abs() < 1e-9, "the release moves it the same: {got:?}");
}

/// A ⇧ drag along the 45° diagonal moves both axes by the same distance: Align Edges is skipped there, since snapping
/// each axis on its own would break the line ([3, 3] became [2.7, 3.4]). The shape at (10.3, 10.6) moves to
/// (13.3, 13.6), and the live outline, the readout and the release agree.
#[test]
fn a_shift_locked_diagonal_move_skips_align_edges() {
    use craft::ui::runtime::env::{Env, UnitKind};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.extras.snap = false;
    let id = shape(&mut app, true);
    // Select the shape's component first: only a drag that starts on a selected component locks.
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 20.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 21.5, y: 21.5, pressure: 1.0 }, Modifiers::NONE);
    let response = tool_event_response(&mut app, ToolEvent::Move { x: 23.0, y: 23.0, pressure: 1.0 }, Modifiers::SHIFT);
    let readout = response.readout.expect("the moved shape requests a readout");
    let units = Env::of_root(app.ctx()).units();
    let values = readout.rows.iter().map(|(_, value)| value.clone()).collect::<Vec<_>>();
    assert_eq!(values, [3.0, 3.0].map(|v: f64| units.text(UnitKind::Pixels, v, 1..=1)).to_vec(), "the readout");
    let doc = app.session.active().unwrap().doc.id;
    let shown = super::vector_ui::overlay::overlay_paths(&app, doc);
    let (_, path, _) = shown.iter().find(|(r, ..)| *r == crate::direct_select::PathRef::Layer(id.0)).expect("the shape's outline shows");
    let anchors = || path.subpaths.iter().flat_map(|s| s.knots.iter()).map(|k| k.anchor);
    let (x0, y0) = (anchors().map(|p| p.x).fold(f64::MAX, f64::min), anchors().map(|p| p.y).fold(f64::MAX, f64::min));
    assert!((x0 - 13.3).abs() < 1e-9 && (y0 - 13.6).abs() < 1e-9, "the preview starts at ({x0}, {y0})");
    tool_event(&mut app, ToolEvent::Up { x: 23.0, y: 23.0 }, Modifiers::SHIFT);
    let got = bounds(&app, id);
    assert!((got.0 - 13.3).abs() < 1e-9 && (got.1 - 13.6).abs() < 1e-9, "the release moves it the same: {got:?}");
}
