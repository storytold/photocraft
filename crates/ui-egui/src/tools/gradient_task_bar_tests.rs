//! The gradient fill layer's contextual task bar (#19545) through the real canvas, its widgets and the existing
//! commands: an 800 x 600 document whose empty top layer became a Gradient fill layer drawn from (200, 300) to
//! (600, 300), at 100 % zoom, as the issue measured.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Fill, GradientStyle, LayerContent, LayerId};
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const START: [f64; 2] = [200.0, 300.0];
const END: [f64; 2] = [600.0, 300.0];

/// The document above with `tool`, foreground red and background blue.
fn harness(tool: Tool) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
    let id = app.run("gradient.fill.create", json!({"from": START, "to": END})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool_options.gradient_classic = false;
    app.ui.tool = tool;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [400.0, 300.0];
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

fn undo_label(h: &AppHarness) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn fill(h: &AppHarness, id: LayerId) -> Fill {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Fill(f @ Fill::Gradient { .. }) => f.clone(),
        _ => panic!("not a gradient fill layer"),
    }
}

/// The fill's layout fields: style, angle, scale, offset and reverse.
fn layout(f: &Fill) -> (GradientStyle, f32, f32, (f32, f32), bool) {
    match f {
        Fill::Gradient { style, angle, scale, offset, reverse, .. } => (*style, *angle, *scale, *offset, *reverse),
        other => panic!("not a gradient: {other:?}"),
    }
}

/// A fill's colour stops and opacity stops.
type Stops = (Vec<(f32, photocraft_doc::Color)>, Vec<(f32, f32)>);

/// The fill's colour stops and opacity stops.
fn stops(f: &Fill) -> Stops {
    match f {
        Fill::Gradient { stops, opacity_stops, .. } => (stops.clone(), opacity_stops.clone()),
        other => panic!("not a gradient: {other:?}"),
    }
}

/// The fill's start point in document pixels, as `gradient.fill.get` reports it.
fn start(h: &mut AppHarness, id: LayerId) -> [f64; 2] {
    let got = h.state_mut().run("gradient.fill.get", json!({"layer": id.0})).unwrap();
    [got["from"][0].as_f64().unwrap(), got["from"][1].as_f64().unwrap()]
}

/// The left edge of the widget named `label` on screen.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

/// Where document point `at` is on screen.
fn screen(h: &AppHarness, at: [f64; 2]) -> egui::Pos2 {
    crate::canvas::testing::to_screen(h.state(), at)
}

#[test]
fn bar_shows_for_the_gradient_move_and_brush_tools_and_inspect_reports_it() {
    for tool in [Tool::Gradient, Tool::Move, Tool::Brush] {
        let (mut h, _) = harness(tool);
        let rect = bar(&h).unwrap_or_else(|| panic!("{tool:?}: a selected gradient fill layer shows the bar"));
        let inspected = inspect_task_bar(&mut h);
        assert_eq!((inspected["visible"].as_bool(), inspected["rect"].clone()), (Some(true), json!(rect)), "{tool:?}: ui.inspect reports the bar");
    }
}

#[test]
fn home_over_the_document_takes_the_bar_out_of_inspect() {
    let (mut h, _) = harness(Tool::Move);
    assert_eq!(inspect_task_bar(&mut h)["visible"].as_bool(), Some(true), "the bar shows on the canvas");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.home", json!({})).unwrap();
    h.run_steps(3);
    assert!(h.state_mut().home_screen_up(), "Home replaces the canvas");
    assert_eq!(inspect_task_bar(&mut h)["visible"].as_bool(), Some(false), "Home shows no task bar");
}

#[test]
fn bar_controls_come_in_the_reference_order_with_their_names_and_tooltips() {
    let (h, _) = harness(Tool::Move);
    let order = ["Fill layer gradient", "Fill layer gradient presets", "Fill layer gradient style", "Reverse gradient", "Gradient properties", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    let rect = bar(&h).expect("the bar shows");
    let bar_rect = egui::Rect::from_min_max(egui::pos2(rect[0], rect[1]), egui::pos2(rect[2], rect[3]));
    for label in order {
        let node = h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}"));
        assert!(bar_rect.contains(node.rect().center()), "{label} sits in the bar");
    }
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Fill layer gradient style").accesskit_node().value().as_deref(), Some("Linear"), "the current style");
}

#[test]
fn no_bar_for_a_hidden_lock_all_or_mask_targeted_fill_layer_other_layers_crop_or_the_bar_turned_off() {
    let (mut h, id) = harness(Tool::Move);
    h.state_mut().run("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    h.run_steps(3);
    assert!(bar(&h).is_none() && super::target(h.state()).is_none(), "a hidden fill layer: no bar");

    let (mut h, id) = harness(Tool::Move);
    h.state_mut().run("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    h.run_steps(3);
    assert!(bar(&h).is_none() && super::target(h.state()).is_none(), "Lock All: no bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().session.active_mut().unwrap().channel_view.target = ChannelTarget::LayerMask;
    h.run_steps(3);
    assert!(bar(&h).is_none() && super::target(h.state()).is_none(), "the mask targeted: no gradient bar (the layer mask's own bar has not landed)");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().run("channel.target", json!({"colors": [0]})).unwrap();
    h.run_steps(3);
    assert!(matches!(h.state().session.active().unwrap().channel_view.target, ChannelTarget::Color(_)), "the red channel is the target");
    assert!(bar(&h).is_none() && super::target(h.state()).is_none(), "a colour channel targeted: no bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(3);
    assert!(super::target(h.state()).is_none(), "a pixel layer is not this bar's");

    let (mut h, _) = harness(Tool::Crop);
    h.run_steps(2);
    assert!(super::target(h.state()).is_none(), "the Crop tool has its own bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(3);
    assert!(bar(&h).is_none(), "Window > Contextual Task Bar off: no bar");
}

/// A fill inside an ellipse frame with the Frame tool: the frame's bar alone shows, so a dragged, unpinned bar keeps
/// its place over repaints instead of two bars taking turns at the shared placement.
#[test]
fn a_fill_inside_a_frame_whose_bar_shows_leaves_the_bar_to_the_frame() {
    let (mut h, id) = harness(Tool::Frame);
    let frame = h.state_mut().run("layer.new.frame", json!({"x": 100, "y": 100, "width": 600, "height": 400, "shape": "ellipse"})).unwrap();
    let frame = frame["layer"].as_u64().unwrap();
    h.state_mut().run("layer.moveTo", json!({"layer": id.0, "target": frame, "position": "into"})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.run_steps(4);
    assert!(crate::frame_tool::task_bar::wanted(h.state()).is_some(), "the frame's bar is wanted for the fill inside it");
    assert!(bar(&h).is_none() && super::target(h.state()).is_none(), "no gradient bar beside the frame's");
    h.state_mut().ui.panels.task_bar.offset = Some([30.0, 40.0]);
    h.run_steps(4);
    assert_eq!(h.state().ui.panels.task_bar.offset, Some([30.0, 40.0]), "the dragged place survives repaints");
}

#[test]
fn the_bar_stays_for_the_fill_layer_with_the_background_selected_too() {
    let (mut h, id) = harness(Tool::Gradient);
    let background = h.state().session.active().unwrap().doc.layers[0].id.0;
    h.state_mut().run("layer.select", json!({"layers": [background, id.0]})).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    assert!(bar(&h).is_some(), "two layers selected, the fill layer active: the bar stays");
}

/// Asserts the bar is centred under the screen bounds `min`..`max` of the gradient control and close below them.
fn assert_centred_under(h: &AppHarness, min: egui::Pos2, max: egui::Pos2, what: &str) {
    let rect = bar(h).unwrap_or_else(|| panic!("{what}: the bar shows"));
    let centre = (rect[0] + rect[2]) / 2.0;
    assert!((centre - (min.x + max.x) / 2.0).abs() < 2.0, "{what}: centred on the control, bar {rect:?} vs control {min:?}..{max:?}");
    assert!(rect[1] > max.y, "{what}: below the control, bar top {} vs control bottom {}", rect[1], max.y);
    assert!(rect[1] - max.y < 60.0, "{what}: close under the control: {}", rect[1] - max.y);
}

#[test]
fn the_bar_is_centred_close_under_a_horizontal_and_a_diagonal_line_and_a_radial_circle() {
    let (mut h, id) = harness(Tool::Gradient);
    let (a, b) = (screen(&h, START), screen(&h, END));
    assert_centred_under(&h, a.min(b), a.max(b), "horizontal line");

    let (from, to) = ([300.0, 150.0], [500.0, 250.0]);
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "from": from, "to": to})).unwrap();
    h.run_steps(4);
    let (a, b) = (screen(&h, from), screen(&h, to));
    assert_centred_under(&h, a.min(b), a.max(b), "diagonal line");

    // Radial from (400, 200) to (500, 200): the circle of radius 100 around (400, 200).
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "from": [400.0, 200.0], "to": [500.0, 200.0]})).unwrap();
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "style": "radial"})).unwrap();
    h.run_steps(4);
    let (min, max) = (screen(&h, [300.0, 100.0]), screen(&h, [500.0, 300.0]));
    assert_centred_under(&h, min, max, "radial circle");
}

#[test]
fn a_circle_that_runs_past_the_view_keeps_the_bar_below_its_centre_inside_the_view() {
    let (mut h, id) = harness(Tool::Gradient);
    // Radius 300 around (400, 500): the circle's top is in the view, its bottom far below it.
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "from": [400.0, 500.0], "to": [700.0, 500.0]})).unwrap();
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "style": "radial"})).unwrap();
    h.run_steps(6);
    let rect = bar(&h).expect("the bar shows");
    let centre = screen(&h, [400.0, 500.0]);
    let below = screen(&h, [400.0, 800.0]);
    assert!(below.y > 900.0, "the circle runs past the view's bottom: {below:?}");
    assert!(rect[1] > centre.y, "the bar stays below the circle's centre, not flipped above the circle: {rect:?} vs {centre:?}");
    assert!(rect[3] <= 900.0, "inside the view: {rect:?}");
}

#[test]
fn without_the_gradient_line_the_bar_stays_where_it_was() {
    let (mut h, id) = harness(Tool::Gradient);
    let at_line = bar(&h).expect("the bar shows under the line");
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    assert_eq!(bar(&h), Some(at_line), "switching to Move leaves the bar where it was");

    // An edit with no on-canvas line (Move active) leaves the bar where it was.
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "from": [200.0, 100.0], "to": [600.0, 100.0]})).unwrap();
    h.run_steps(4);
    assert_eq!(bar(&h), Some(at_line), "the bar keeps its place while no line shows");

    // The Gradient tool shows the line again, and the bar follows it up.
    h.state_mut().ui.tool = Tool::Gradient;
    h.run_steps(4);
    let moved = bar(&h).expect("the bar shows");
    assert!(moved[1] < at_line[1], "the bar follows the line again: {moved:?} vs {at_line:?}");
    let line = screen(&h, [200.0, 100.0]);
    assert!(moved[1] > line.y, "under the moved line");
}

#[test]
fn a_preset_changes_the_stops_in_one_step_keeps_the_layout_and_keeps_the_picker_open() {
    let (mut h, id) = harness(Tool::Move);
    let before = fill(&h, id);
    let steps = history(&h);
    h.get_by_label("Fill layer gradient presets").click();
    h.run_steps(4);
    assert_eq!(h.get_by_label("Fill layer gradient presets").accesskit_node().data().is_expanded(), Some(true), "the arrow reads expanded");
    h.get_by_label("Foreground to Transparent").click();
    h.run_steps(4);
    let after = fill(&h, id);
    assert_eq!(history(&h), steps + 1, "one history step");
    assert_eq!(undo_label(&h).as_deref(), Some("Change gradient preset"));
    assert!(stops(&after).1.iter().any(|(_, a)| *a < 1.0), "the preset's transparency reaches the fill: {:?}", stops(&after));
    assert_ne!(stops(&after), stops(&before), "the stops changed");
    assert_eq!(layout(&after), layout(&before), "style, angle, scale, offset and reverse stay");
    assert!(h.query_by_label("Black, White").is_some(), "the picker stays open");
    assert_eq!(
        h.state().ui.presets_ui.selected.get("gradients").map(String::as_str),
        Some("Foreground to Transparent"),
        "the clicked preset is the ringed one"
    );
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(fill(&h, id), before, "one undo restores the fill");
}

#[test]
fn the_display_type_changes_the_style_in_one_step_and_keeps_the_start() {
    let (mut h, id) = harness(Tool::Gradient);
    let before = fill(&h, id);
    let from = start(&mut h, id);
    let steps = history(&h);
    let line_bar = bar(&h).expect("the bar shows");
    h.get_by_role_and_label(Role::ComboBox, "Fill layer gradient style").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Radial").click();
    h.run_steps(4);
    let after = fill(&h, id);
    assert_eq!(history(&h), steps + 1, "one history step");
    assert_eq!(layout(&after).0, GradientStyle::Radial);
    assert_eq!(stops(&after), stops(&before), "the stops stay");
    let now = start(&mut h, id);
    assert!((now[0] - from[0]).abs() < 1e-3 && (now[1] - from[1]).abs() < 1e-3, "the start becomes the centre: {now:?} vs {from:?}");
    let circle_bar = bar(&h).expect("the bar shows");
    assert!(circle_bar[1] > line_bar[1], "the bar moves under the circle: {circle_bar:?} vs {line_bar:?}");
}

#[test]
fn reverse_toggles_in_one_step_each_and_keeps_the_stops() {
    let (mut h, id) = harness(Tool::Move);
    let before = fill(&h, id);
    let steps = history(&h);
    h.get_by_label("Reverse gradient").click();
    h.run_steps(4);
    assert!(layout(&fill(&h, id)).4, "reversed");
    assert_eq!(stops(&fill(&h, id)), stops(&before), "the stop list is not reordered");
    assert_eq!(history(&h), steps + 1, "one history step");
    h.get_by_label("Reverse gradient").click();
    h.run_steps(4);
    assert!(!layout(&fill(&h, id)).4, "back to not reversed");
    assert_eq!(history(&h), steps + 2, "one more history step");
}

#[test]
fn properties_shows_the_properties_panel_without_a_history_step() {
    let (mut h, _) = harness(Tool::Move);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.properties", json!({"show": false})).unwrap();
    h.run_steps(2);
    assert!(!crate::panels::panel_docking::is_shown(h.state(), "properties"));
    let before = history(&h);
    h.get_by_label("Gradient properties").click();
    h.run_steps(4);
    assert!(crate::panels::panel_docking::is_shown(h.state(), "properties"), "the Properties panel shows");
    assert_eq!(history(&h), before, "no document edit");
}

#[test]
fn hide_bar_turns_the_bar_off() {
    let (mut h, _) = harness(Tool::Move);
    h.get_by_label("More options").click();
    h.run_steps(3);
    h.get_by_label("Hide bar").click();
    h.run_steps(4);
    assert!(!h.state().ui.panels.context_task_bar, "Hide bar unticks Window > Contextual Task Bar");
    assert!(bar(&h).is_none());
}

#[test]
fn the_bar_follows_the_line_a_drag_in_properties_previews() {
    let (mut h, id) = harness(Tool::Gradient);
    let at_line = bar(&h).expect("the bar shows under the line");
    let committed = fill(&h, id);
    // A drag in Properties previews the line higher up before anything is committed.
    crate::tools::gradient_ui::testing::drag_in_panel(h.state_mut(), id, json!({"from": [200.0, 100.0], "to": [600.0, 100.0]}));
    h.run_steps(4);
    let moved = bar(&h).expect("the bar shows");
    assert_eq!(fill(&h, id), committed, "nothing committed yet");
    assert!(moved[1] < at_line[1], "the bar follows the previewed line up: {moved:?} vs {at_line:?}");
    assert!(moved[1] > screen(&h, [200.0, 100.0]).y, "under the previewed line");
}

#[test]
fn a_press_that_closed_the_picker_off_its_opener_does_not_swallow_the_next_activation() {
    let (mut h, _) = harness(Tool::Move);
    let expanded = |h: &AppHarness| h.get_by_label("Fill layer gradient presets").accesskit_node().data().is_expanded();
    h.get_by_label("Fill layer gradient presets").click();
    h.run_steps(4);
    assert_eq!(expanded(&h), Some(true), "the picker opens");
    // Press on the arrow (which closes the picker), drag off it and release elsewhere: no click.
    let at = h.get_by_label("Fill layer gradient presets").rect().center();
    let away = egui::pos2(20.0, 20.0);
    h.hover_at(at);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::default() });
    h.run_steps(2);
    h.hover_at(away);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: away, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::default() });
    h.run_steps(3);
    assert_ne!(expanded(&h), Some(true), "the press closed the picker");
    // An activation without a pointer press (assistive technology, the keyboard) opens it again.
    h.get_by_label("Fill layer gradient presets").click_accesskit();
    h.run_steps(4);
    assert_eq!(expanded(&h), Some(true), "the next activation opens the picker");
}

#[test]
fn the_bar_follows_the_end_handle_while_it_is_dragged_on_the_canvas() {
    let (mut h, id) = harness(Tool::Gradient);
    let at_line = bar(&h).expect("the bar shows under the line");
    let committed = fill(&h, id);
    let (from, to) = (screen(&h, END), screen(&h, [600.0, 500.0]));
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(from + (to - from) * 0.5));
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(2);
    assert_eq!(fill(&h, id), committed, "nothing is committed before the release");
    let dragged = bar(&h).expect("the bar shows during the drag");
    assert!(dragged[1] > at_line[1] + 100.0, "the bar follows the dragged handle down: {dragged:?} vs {at_line:?}");
    assert!(dragged[1] > to.y, "under the dragged end: {dragged:?} vs {to:?}");
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(4);
    assert_ne!(fill(&h, id), committed, "the release commits the drag");
    let after = bar(&h).expect("the bar shows after the release");
    assert!((after[1] - dragged[1]).abs() < 2.0, "the bar stays where the drag left it: {after:?} vs {dragged:?}");
}

#[test]
fn new_gradient_in_the_picker_saves_the_fill_layers_gradient() {
    let (mut h, id) = harness(Tool::Move);
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "stops": [[0.0, [0.0, 1.0, 0.0, 1.0]], [1.0, [1.0, 1.0, 0.0, 1.0]]]})).unwrap();
    h.run_steps(4);
    let listed = |h: &mut AppHarness| h.state_mut().run("gradient.presets.list", json!({})).unwrap()["groups"].to_string();
    let before = listed(&mut h);
    h.get_by_label("Fill layer gradient presets").click();
    h.run_steps(4);
    h.get_by_label("New Gradient…").click();
    h.run_steps(4);
    let after = listed(&mut h);
    assert_ne!(after, before, "a preset was added");
    let groups: serde_json::Value = serde_json::from_str(&after).unwrap();
    let custom =
        groups.as_array().unwrap().iter().flat_map(|g| g["presets"].as_array().unwrap().clone()).find(|p| p["name"] == "Custom").expect("the new preset");
    assert_eq!(
        custom["stops"].to_string().to_lowercase(),
        json!([[0.0, "#00ff00"], [1.0, "#ffff00"]]).to_string().to_lowercase(),
        "the layer's stops, not the tool's: {custom}"
    );
}
