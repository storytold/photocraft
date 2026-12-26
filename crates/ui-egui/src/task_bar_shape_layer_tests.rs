//! The shape layer's contextual task bar (#16755) through the real canvas, its widgets and the existing commands.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::vector::LiveShape;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with a red 120 x 80 rectangle shape layer "Shape" at 100,100, selected, with `tool`.
fn harness(tool: Tool) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.renameLayer", json!({"layer": id, "name": "Shape"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = tool;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    (h, LayerId(id))
}

fn bar(h: &AppHarness) -> Option<[f32; 4]> {
    super::shown_rect(h.state(), &h.ctx)
}

/// `ui.inspect`'s `taskBar`, through the control channel.
fn inspect_task_bar(h: &mut AppHarness) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    reply["result"]["taskBar"].clone()
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn radii(h: &AppHarness, id: LayerId) -> [f64; 4] {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => match sh.live {
            Some(LiveShape::Rect { radii, .. }) => radii,
            ref other => panic!("not a live rectangle: {other:?}"),
        },
        _ => panic!("not a shape layer"),
    }
}

/// The left edge of the widget named `label` on screen.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

#[test]
fn bar_shows_centred_under_the_shape_at_every_zoom() {
    let (mut h, _) = harness(Tool::Move);
    let rect = bar(&h).expect("a selected rectangle shape layer shows the bar");
    let inspected = inspect_task_bar(&mut h);
    assert_eq!((inspected["visible"].as_bool(), inspected["rect"].clone()), (Some(true), json!(rect)), "ui.inspect reports the bar");
    // #17451: the gap is a screen distance, so it stays the same at every zoom.
    let gaps = [0.5, 1.0, 2.0].map(|zoom| {
        h.state_mut().ui.views[0].zoom = zoom;
        h.run_steps(4);
        let rect = bar(&h).expect("the bar shows");
        let bottom = crate::canvas::testing::view(h.state()).unwrap().to_screen(craft::behavior::kurbo::Point::new(160.0, 180.0));
        let centre = (rect[0] + rect[2]) / 2.0;
        assert!((centre - bottom.x).abs() < 1.0, "zoom {zoom}: centred under the shape: bar {centre} vs shape {}", bottom.x);
        rect[1] - bottom.y
    });
    assert!(gaps.iter().all(|gap| *gap > 0.0 && *gap < 40.0 && (gap - gaps[0]).abs() < 1.0), "close under the shape at every zoom: {gaps:?}");
}

#[test]
fn bar_controls_come_in_the_reference_order_with_their_names() {
    let (h, _) = harness(Tool::Move);
    let order = ["Fill", "Stroke", "Stroke width", "Stroke style", "Corner radius", "Duplicate layer", "More properties", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    // The visible labels in front of the chips.
    assert!(h.query_by_label("Fill").is_some() && h.query_by_label("Stroke").is_some());
}

#[test]
fn no_bar_for_crop_transform_several_layers_or_other_layers() {
    let (mut h, _) = harness(Tool::Crop);
    h.run_steps(2);
    assert!(bar(&h).is_none() && !super::eligible(h.state()), "the Crop tool has its own bar");

    let (mut h, id) = harness(Tool::Move);
    let other = h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [10, 10, 20, 20], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": other, "mode": "add"})).unwrap();
    h.run_steps(3);
    assert!(!super::eligible(h.state()), "two layers selected: no bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(3);
    assert!(!super::eligible(h.state()), "a pixel layer is not this bar's");

    let (mut h, _) = harness(Tool::Move);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(!super::eligible(h.state()), "Free Transform shows its own bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(3);
    assert!(bar(&h).is_none(), "Window > Contextual Task Bar off: no bar");
}

#[test]
fn no_bar_for_a_shape_in_a_hidden_group() {
    let (mut h, id) = harness(Tool::Move);
    let group = LayerId(h.state_mut().run("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.run_steps(3);
    assert!(super::eligible(h.state()), "a shape inside a shown group keeps its bar");
    h.state_mut()
        .session
        .edit("hide group", |doc, _| {
            doc.layer_mut(group).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    h.run_steps(3);
    assert!(h.state().session.active().unwrap().doc.layer(id).unwrap().visible, "the shape's own flag stays on");
    assert!(bar(&h).is_none() && !super::eligible(h.state()), "a shape in a hidden group is not shown: no bar");
}

#[test]
fn duplicate_layer_adds_one_step_and_selects_the_copy_above() {
    let (mut h, id) = harness(Tool::Move);
    let before = history(&h);
    h.get_by_label("Duplicate layer").click();
    h.run_steps(4);
    assert_eq!(history(&h), before + 1, "one history step");
    assert!(!h.state().dialog_open(), "no Duplicate Layer dialog");
    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Duplicate Layer"));
    let copy = st.active_layer.unwrap();
    assert_ne!(copy, id);
    assert_eq!(st.selected_layers(), &[copy], "the copy is selected");
    assert_eq!(st.doc.layer(copy).unwrap().name, "Shape copy");
    let order: Vec<LayerId> = st.doc.layers.iter().map(|l| l.id).collect();
    let (at, copy_at) = (order.iter().position(|l| *l == id).unwrap(), order.iter().position(|l| *l == copy).unwrap());
    assert_eq!(copy_at, at + 1, "the copy sits right above the original");
    let bounds = |l: LayerId| match &st.doc.layer(l).unwrap().content {
        LayerContent::Shape(sh) => sh.path.control_bounds(),
        _ => None,
    };
    assert_eq!(bounds(copy), bounds(id), "same bounds");
}

#[test]
fn more_properties_shows_the_properties_panel() {
    let (mut h, _) = harness(Tool::Move);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.properties", json!({"show": false})).unwrap();
    h.run_steps(2);
    assert!(!crate::panels::panel_docking::is_shown(h.state(), "properties"));
    let before = history(&h);
    h.get_by_label("More properties").click();
    h.run_steps(4);
    assert!(crate::panels::panel_docking::is_shown(h.state(), "properties"), "the Properties panel shows");
    // A second click keeps it shown: More properties never hides the panel.
    h.get_by_label("More properties").click();
    h.run_steps(4);
    assert!(crate::panels::panel_docking::is_shown(h.state(), "properties"));
    assert_eq!(history(&h), before, "no document edit");
}

/// Types `text` into the Corner radius popover's field named `name` and commits it with Enter.
fn type_radius(h: &mut AppHarness, name: &str, text: &str) {
    let field = h.get_all_by_label(name).find(|n| n.accesskit_node().role() != egui::accesskit::Role::Button).expect("a field");
    field.click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    let field = h.get_all_by_label(name).find(|n| n.accesskit_node().role() != egui::accesskit::Role::Button).expect("a field");
    field.type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn corner_radius_popover_sets_all_corners_then_one_corner_one_step_each() {
    let (mut h, id) = harness(Tool::Move);
    h.get_by_label("Corner radius").click();
    h.run_steps(4);
    for name in ["Top Left", "Top Right", "Bottom Left", "Bottom Right"] {
        assert!(h.query_by_label(name).is_some(), "the popover has {name}");
    }
    let before = history(&h);
    type_radius(&mut h, "Corner radius", "12");
    assert_eq!(radii(&h, id), [12.0; 4], "all corners");
    assert_eq!(history(&h), before + 1, "one step for all corners");
    type_radius(&mut h, "Bottom Left", "4");
    assert_eq!(radii(&h, id), [12.0, 12.0, 12.0, 4.0], "Bottom Left is the radii's fourth corner");
    assert_eq!(history(&h), before + 2, "one step for one corner");
}

#[test]
fn fill_and_stroke_edit_the_layer_as_the_options_bar_does() {
    let (mut h, id) = harness(Tool::Move);
    let layer = |h: &AppHarness| match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.clone(),
        _ => panic!("not a shape layer"),
    };
    let t = super::target(h.state()).unwrap();
    let gradients = [
        photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(0.0, 0.0, 0.0, 1.0)),
        photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(0.0, 0.0, 0.0, 1.0)),
    ];
    let blue = craft::color_ui::ui::Paint::Solid(craft::theme::Srgba::new(0.0, 0.0, 1.0, 1.0));
    let set = |paint: craft::color_ui::ui::Paint| {
        craft::behavior::EditEvent::set(craft::behavior::Mixed::Same(craft::color_ui::ui::Paint::None), paint, std::sync::Arc::from("Fill"), None)
    };
    let before = history(&h);
    let ctx = h.ctx.clone();
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Fill(set(blue.clone())), super::Change::Stroke(set(blue))]);
    let sh = layer(&h);
    assert_eq!(crate::shape_paint_ui::color_of(sh.fill.as_ref().unwrap()), Some([0.0, 0.0, 1.0, 1.0]), "the fill is blue");
    let stroke = sh.stroke.expect("a stroke was added");
    assert_eq!(crate::shape_paint_ui::color_of(&stroke.paint), Some([0.0, 0.0, 1.0, 1.0]));
    assert!(stroke.width > 0.0, "the stroke shows: {}", stroke.width);
    assert_eq!(history(&h), before + 2, "one step per change");
    let t = super::target(h.state()).unwrap();
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Stroke(set(craft::color_ui::ui::Paint::None))]);
    assert!(layer(&h).stroke.is_none(), "No Color removes the stroke");
}

#[test]
fn stroke_width_cell_edits_the_layer() {
    use craft::draw::ui::shape::ShapeChange;
    let (mut h, id) = harness(Tool::Move);
    let ctx = h.ctx.clone();
    let black = photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(0.0, 0.0, 0.0, 1.0));
    let gradients = [black.clone(), black];
    let stroke = |h: &AppHarness| match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.stroke.clone(),
        _ => None,
    };
    let set = |before, after| craft::behavior::EditEvent::set(craft::behavior::Mixed::Same(before), after, std::sync::Arc::from("Stroke"), None);
    let before = history(&h);
    let t = super::target(h.state()).unwrap();
    let width = set(ShapeChange::StrokeWidth(0.0), ShapeChange::StrokeWidth(5.0));
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Cells(width)]);
    assert_eq!(stroke(&h).map(|s| s.width), Some(5.0), "the width cell gives the shape a 5 px stroke");
    assert_eq!(history(&h), before + 1, "one step");
}

#[test]
fn a_stroke_type_picked_in_the_bar_dashes_the_layers_stroke_in_one_step() {
    let (mut h, id) = harness(Tool::Move);
    h.state_mut().run("shape.edit", json!({"layer": id.0, "stroke": {"color": "#000000", "width": 4}})).unwrap();
    h.run_steps(4);
    let stroke = |h: &AppHarness| match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.stroke.clone().expect("a stroke"),
        _ => panic!("not a shape layer"),
    };
    assert!(stroke(&h).dashes.is_empty(), "solid at first");
    let before = history(&h);
    h.get_by_label("Stroke style").click();
    h.run_steps(4);
    h.get_by_label("Dashed").click();
    h.run_steps(4);
    assert!(!stroke(&h).dashes.is_empty(), "dashed");
    assert_eq!(stroke(&h).width, 4.0, "the width stays");
    assert_eq!(history(&h), before + 1, "one step");
}

const MORE_PROPERTIES_CALLOUT: &str = "Properties of the layer are shown";

/// A rectangle shape with another tab (Adjustments) in front of Properties, before More properties is clicked. The clock
/// steps 1/60 s, so a test's steps stay far below the callout's six seconds and its timeout closes nothing.
fn more_properties_harness() -> AppHarness {
    let mut h: AppHarness = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
    });
    h.state_mut().run("file.new", json!({"width": 400, "height": 300})).unwrap();
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#ff0000"})).unwrap();
    h.run_steps(6);
    crate::panel_docking::show_panel(h.state_mut(), "adjustments", Some(true)).unwrap();
    h.run_steps(6);
    assert!(h.query_by_label(MORE_PROPERTIES_CALLOUT).is_none());
    h
}

/// #17451: More properties points at the Properties panel, also when another tab was in front of it, and a press
/// elsewhere that runs no command takes the callout away. The whole app, as the docked panels replay while nothing
/// they show changes.
#[test]
fn more_properties_points_at_the_panel_until_a_press_elsewhere() {
    let mut h = more_properties_harness();
    h.get_by_label("More properties").click();
    h.run_steps(20);
    assert!(h.state().properties_callout_announced, "the callout is announced once it draws");
    let panel = crate::panel_docking::probe::group_rect(&h, "properties").expect("the Properties panel shows");
    let callout = h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().expect("the callout shows").rect();
    assert!(callout.max.x <= panel.min.x && panel.y_range().contains(callout.center().y), "beside the panel: {callout:?} vs {panel:?}");
    // The pasteboard, clear of the callout and of its anchor (the panel), where a press closes nothing. The button stays
    // down, so no command runs and only the press can close the callout.
    let elsewhere = egui::pos2(250.0, 750.0);
    assert!(!callout.contains(elsewhere) && !panel.expand(24.0).contains(elsewhere), "{callout:?}, {panel:?}");
    let before = history(&h);
    h.hover_at(elsewhere);
    h.run_steps(30);
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_some(), "the pointer alone leaves it up");
    h.event(egui::Event::PointerButton { pos: elsewhere, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(30);
    assert!(h.query_by_label(MORE_PROPERTIES_CALLOUT).is_none(), "a press elsewhere closes it");
    assert_eq!(history(&h), before, "and it ran no command");
}

/// #17451: a command takes the callout away too.
#[test]
fn more_properties_callout_closes_on_a_command() {
    let mut h = more_properties_harness();
    h.get_by_label("More properties").click();
    h.run_steps(20);
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_some(), "the callout shows");
    let layers = |h: &AppHarness| h.state().session.active().unwrap().doc.layers.len();
    let before = layers(&h);
    // By its shortcut: a click would close the callout as a press elsewhere.
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    h.run_steps(30);
    assert_eq!(layers(&h), before + 1, "the layer is duplicated");
    assert!(h.query_by_label(MORE_PROPERTIES_CALLOUT).is_none(), "a command closes it");
}

/// #17451: the callout does not wait for the Properties panel to come back: a tab in front of it takes the callout
/// away, and it does not show again when the panel returns.
#[test]
fn more_properties_callout_does_not_return_when_the_panel_comes_back() {
    let mut h = more_properties_harness();
    h.get_by_label("More properties").click();
    h.run_steps(20);
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_some(), "the callout shows");
    crate::panel_docking::show_panel(h.state_mut(), "adjustments", Some(true)).unwrap();
    h.run_steps(20);
    assert!(!crate::panel_docking::is_front(h.state(), "properties"), "another tab is in front");
    assert!(!h.state().properties_callout, "the flag ends with the panel's showing");
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(20);
    assert!(crate::panel_docking::is_front(h.state(), "properties"), "the panel is back");
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_none(), "the callout does not come back with no click");
}

/// #17451: Tab hides the panels without a change of the layout, so Properties stays in front in it. The callout ends
/// all the same and does not show when the panels come back.
#[test]
fn more_properties_callout_does_not_return_when_the_panels_are_hidden_and_shown() {
    let mut h = more_properties_harness();
    h.get_by_label("More properties").click();
    h.run_steps(20);
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_some(), "the callout shows");
    h.key_press(egui::Key::Tab);
    h.run_steps(20);
    assert!(h.query_all_by_label("Layers").next().is_none(), "Tab hides the panels");
    assert!(!h.state().properties_callout, "the flag ends with the panels' hiding");
    h.key_press(egui::Key::Tab);
    h.run_steps(20);
    assert!(h.query_all_by_label("Layers").next().is_some(), "the panels are back");
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_none(), "the callout does not come back with no click");
}

/// #17451: Full Screen Mode hides the docks and keeps the bar. More properties there leaves no callout waiting for the
/// panels, which come back with Standard Screen Mode.
#[test]
fn more_properties_callout_does_not_wait_for_full_screen_to_end() {
    let mut h = more_properties_harness();
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    h.run_steps(20);
    assert!(h.query_all_by_label("Layers").next().is_none(), "Full Screen hides the panels");
    h.get_by_label("More properties").click();
    h.run_steps(20);
    assert!(crate::panel_docking::is_front(h.state(), "properties"), "the click brought Properties to the front");
    assert!(!h.state().properties_callout_announced, "nothing is announced where the callout does not draw");
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::Standard;
    h.run_steps(20);
    assert!(h.query_all_by_label("Layers").next().is_some(), "the panels are back");
    assert!(h.query_all_by_label(MORE_PROPERTIES_CALLOUT).next().is_none(), "no callout without a click");
}

#[test]
fn hide_bar_from_the_more_menu_turns_the_bar_off() {
    let (mut h, _) = harness(Tool::Move);
    h.get_by_label("More options").click();
    h.run_steps(3);
    h.get_by_label("Hide bar").click();
    h.run_steps(4);
    assert!(!h.state().ui.panels.context_task_bar, "Hide bar unticks Window > Contextual Task Bar");
    assert!(bar(&h).is_none());
}

/// [`harness`] with the shape layer `shape.create` makes from `params` selected instead of the rectangle.
fn with_shape(params: serde_json::Value) -> (AppHarness, LayerId) {
    let (mut h, _) = harness(Tool::Move);
    let id = h.state_mut().run("shape.create", params).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(4);
    (h, LayerId(id))
}

/// A closed path with no live geometry, as the Custom Shape tool leaves it.
fn custom_shape() -> serde_json::Value {
    let knots: Vec<_> = [[60.0, 60.0], [140.0, 60.0], [100.0, 120.0]].map(|p| json!({"anchor": p, "in": p, "out": p})).into();
    json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": knots}]}, "fill": "#00ff00"})
}

/// #29033: every kind of shape layer shows the bar, with Corner radius only where the shape has corners to round.
#[test]
fn every_shape_kind_shows_the_bar_with_corner_radius_only_for_shapes_with_corners() {
    let rect = json!([60, 60, 120, 80]);
    let cases = [
        ("ellipse", json!({"kind": "ellipse", "rect": rect}), false),
        ("line", json!({"kind": "line", "from": [60, 60], "to": [180, 140], "weight": 4}), false),
        ("arrow", json!({"kind": "line", "from": [60, 60], "to": [180, 140], "weight": 4, "arrowEnd": true}), false),
        ("custom shape", custom_shape(), false),
        ("triangle", json!({"kind": "triangle", "rect": rect}), true),
        ("polygon", json!({"kind": "polygon", "rect": rect, "sides": 6}), true),
        ("star", json!({"kind": "star", "rect": rect}), true),
    ];
    for (name, params, rounded) in cases {
        let (mut h, _) = with_shape(params);
        assert_eq!(inspect_task_bar(&mut h)["visible"], json!(true), "{name}: the bar shows");
        let mut order = vec!["Fill", "Stroke", "Stroke width", "Stroke style"];
        order.extend(rounded.then_some("Corner radius"));
        order.extend(["Duplicate layer", "More properties", "More options"]);
        let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{name}: left to right {order:?}: {xs:?}");
        assert_eq!(h.query_by_label("Corner radius").is_some(), rounded, "{name}: Corner radius");
    }
}

#[test]
fn corner_radius_of_a_triangle_and_a_polygon_is_one_field_and_one_step() {
    for kind in ["triangle", "polygon"] {
        let (mut h, id) = with_shape(json!({"kind": kind, "rect": [60, 60, 120, 80]}));
        h.get_by_label("Corner radius").click();
        h.run_steps(4);
        assert!(h.query_by_label("Top Left").is_none(), "{kind}: no field per corner");
        let before = history(&h);
        type_radius(&mut h, "Corner radius", "12");
        let LayerContent::Shape(shape) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("{kind}: not a shape") };
        let radius = match shape.live {
            Some(LiveShape::Triangle { corner_radius, .. } | LiveShape::Polygon { corner_radius, .. }) => corner_radius,
            ref other => panic!("{kind}: the live shape is lost: {other:?}"),
        };
        assert_eq!(radius, 12.0, "{kind}");
        assert_eq!(history(&h), before + 1, "{kind}: one step");
    }
}

#[test]
fn an_open_corner_radius_popover_stays_closed_after_a_shape_without_corners() {
    let (mut h, rect) = harness(Tool::Move);
    let ellipse = h.state_mut().run("shape.create", json!({"kind": "ellipse", "rect": [60, 60, 120, 80]})).unwrap()["layer"].clone();
    let select = |h: &mut AppHarness, layer: serde_json::Value| {
        h.state_mut().run("layer.select", json!({"layer": layer})).unwrap();
        h.run_steps(4);
    };
    select(&mut h, json!(rect.0));
    h.get_by_label("Corner radius").click();
    h.run_steps(4);
    assert!(h.query_by_label("Top Left").is_some(), "the popover is open");
    select(&mut h, ellipse);
    assert!(bar(&h).is_some() && h.query_by_label("Corner radius").is_none(), "the ellipse's bar has no Corner radius");
    select(&mut h, json!(rect.0));
    assert!(h.query_by_label("Corner radius").is_some(), "the rectangle's bar is back");
    assert!(h.query_by_label("Top Left").is_none(), "the popover does not open by itself");
}

#[test]
fn a_selection_and_an_open_pen_draft_keep_the_bar_of_other_shapes_away() {
    let (mut h, _) = with_shape(json!({"kind": "ellipse", "rect": [60, 60, 120, 80]}));
    h.state_mut().run("select.rect", json!({"x": 20, "y": 20, "width": 50, "height": 50})).unwrap();
    h.run_steps(3);
    assert!(!super::eligible(h.state()), "the shape's bar gives way");
    assert!(crate::tools::selection_task_bar::eligible(h.state()), "to the selection's");
    h.state_mut().run("select.transformSelection", json!({"dx": -300, "dy": 0})).unwrap();
    h.run_steps(3);
    assert!(h.state().session.active().unwrap().doc.selection.is_some(), "the selection is kept off the canvas");
    assert!(super::eligible(h.state()), "a selection off the canvas has no bar to give way to");

    let (mut h, _) = with_shape(custom_shape());
    assert!(super::eligible(h.state()));
    h.state_mut().ui.pen = Some(crate::vector_ui::PenPath::corners(&[[60.0, 60.0], [140.0, 60.0]], None));
    assert!(super::eligible(h.state()), "a refused draft that waits under another tool hides nothing");
    h.state_mut().ui.tool = Tool::Pen;
    assert!(!super::eligible(h.state()), "no bar in the way of the path being drawn");
}
