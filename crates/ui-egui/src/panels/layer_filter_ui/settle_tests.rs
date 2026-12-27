//! #27780: whatever makes a layer active that the Layers panel filter hides, or hides a selected one, leaves it
//! deselected, with the property rows greyed; undo brings the earlier selection back.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::layers_panel_nodes::{H, harness, layer_id};
use crate::state::Tool;

/// Bottom to top: Background, "Bottom", the smart object "SO" and "Top", each with a square of its own.
fn document() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 800, "height": 500})).unwrap();
    for (name, x) in [("Bottom", 100), ("SO", 300), ("Top", 500)] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.execute("select.rect", json!({"x": x, "y": 100, "width": 100, "height": 100})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        if name == "SO" {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            s.execute("layer.setProps", json!({"name": name})).unwrap();
        }
    }
    s
}

/// What the end of a frame does.
fn settle(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    super::settle::settle(app, &ctx);
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} replies at once") };
    assert_eq!(reply["ok"], true, "{reply}");
}

/// The app, without its window, with `active` selected, then `filter` on.
fn filtered(active: &str, filter: Value) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(document(), crate::Services::default());
    select_filtered(&mut app, active, filter);
    settle(&mut app);
    assert_eq!(selected(&app), [active]);
    app
}

/// Selects `active`, then turns `filter` on, which lists it.
fn select_filtered(app: &mut PhotocraftApp, active: &str, filter: Value) {
    let id = layer_id(app, active).0;
    app.run("layer.select", json!({"layer": id})).unwrap();
    control(app, "ui.set", json!({"layerFilter": filter}));
    assert_eq!(selected(app), [active]);
}

fn selected(app: &PhotocraftApp) -> Vec<String> {
    let st = app.session.active().unwrap();
    st.selected_layers().iter().map(|id| st.doc.layer(*id).unwrap().name.clone()).collect()
}

fn opacity_greyed(h: &H) -> bool {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .expect("the Opacity field")
        .accesskit_node()
        .is_disabled()
}

fn smart() -> Value {
    json!({"by": "kind", "kinds": ["smart"]})
}

fn pixel() -> Value {
    json!({"by": "kind", "kinds": ["pixel"]})
}

/// In the window, whose frames settle the selection: a command that changes the selection, and one that only takes the
/// selected layer out of the list.
#[test]
fn a_layer_the_filter_hides_is_not_selected_after_an_action_and_undo_selects_the_earlier_one() {
    let mut h = harness(document());
    let cases = [
        ("New Layer", "SO", smart(), "layer.new.layer", json!({})),
        ("Delete", "Top", pixel(), "layer.delete", json!({})),
        ("a rename", "Top", json!({"by": "name", "name": "top"}), "layer.setProps", json!({"name": "Zed"})),
    ];
    for (case, active, filter, command, params) in cases {
        select_filtered(h.state_mut(), active, filter);
        h.run_steps(4);
        let steps = h.state().session.active().unwrap().history.past_len();
        h.state_mut().run(command, params).unwrap();
        h.run_steps(4);
        let st = h.state().session.active().unwrap();
        assert_eq!(st.history.past_len(), steps + 1, "{case}: the action ran, and deselecting is no step");
        assert!(st.active_layer.is_none() && selected(h.state()).is_empty(), "{case}: {:?}", selected(h.state()));
        assert!(opacity_greyed(&h), "{case}");

        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(selected(h.state()), [active], "{case}: undo");
        assert!(!opacity_greyed(&h), "{case}: undo");
    }
}

/// The next control request already sees the deselection, but one that picks a hidden layer by id keeps it, and editing
/// that layer does too, and so does a hidden layer selected on the session with no command.
#[test]
fn a_control_request_settles_at_once_and_may_pick_a_hidden_layer_by_id() {
    let mut app = filtered("SO", smart());
    control(&mut app, "engine.execute", json!({"command": "layer.new.layer", "params": {}}));
    assert!(selected(&app).is_empty());

    let top = layer_id(&app, "Top").0;
    control(&mut app, "engine.execute", json!({"command": "layer.select", "params": {"layer": top}}));
    control(&mut app, "engine.execute", json!({"command": "edit.fill", "params": {"color": "#00ff00"}}));
    settle(&mut app);
    assert_eq!(selected(&app), ["Top"]);

    // A hidden layer selected on the session without a command (the Type tool's right-click does it) stays selected.
    let bottom = layer_id(&app, "Bottom");
    app.session.select_layer(bottom).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["Bottom"]);
}

/// The steps of an action work on the layer it made; the selection settles after the last one.
#[test]
fn an_action_finishes_on_the_layer_it_made() {
    let mut app = filtered("SO", smart());
    let steps = vec![ActionStep::new("layer.new.layer", json!({"name": "Made"})), ActionStep::new("edit.fill", json!({"color": "#00ff00"}))];
    app.session.actions_mut().list.push(Action::new("Make", steps)).unwrap();
    let played = app.run("actions.play", json!({"action": "Make"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    settle(&mut app);
    let made = layer_id(&app, "Made");
    assert!(app.session.active().unwrap().doc.layer(made).unwrap().surface().unwrap().content_bounds().width() > 0);
    assert!(selected(&app).is_empty());
}

/// An Auto-Select press on an unlisted layer selects nothing, so the drag moves nothing; a listed one moves.
#[test]
fn an_auto_select_drag_does_not_move_a_hidden_layer() {
    let mut app = PhotocraftApp::new(document(), crate::Services::default());
    testing::window(&mut app, egui::vec2(1600.0, 1200.0));
    testing::shown(&mut app);
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    let filter = super::patched(&app.ui.layer_filter, &pixel()).unwrap();
    super::apply(&mut app, filter).unwrap();
    let drag = |app: &mut PhotocraftApp, x: f64| {
        let steps = app.session.active().unwrap().history.past_len();
        testing::press(app, [x, 150.0], Modifiers::NONE);
        testing::move_to(app, [x, 250.0], Modifiers::NONE);
        testing::release(app, [x, 250.0], Modifiers::NONE);
        app.session.active().unwrap().history.past_len() - steps
    };
    assert_eq!(drag(&mut app, 350.0), 0, "SO is hidden");
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));
    assert!(app.ui.status_error && !app.ui.status.is_empty(), "the status bar says why");

    assert_eq!(drag(&mut app, 150.0), 1, "Bottom is listed");
    assert_eq!(selected(&app), ["Bottom"]);
    assert!(!app.ui.status_error);
    testing::click(&mut app, [350.0, 150.0], Modifiers::SHIFT);
    assert_eq!(selected(&app), ["Bottom"], "Shift adds no hidden layer");
    assert!(app.ui.status_error, "the status bar says why");
}

/// Under the Objects type the same pick works, with no refusal message.
#[test]
fn select_layer_under_cursor_does_not_pick_a_hidden_layer() {
    let mut h = harness(document());
    select_filtered(h.state_mut(), "Bottom", pixel());
    h.run_steps(2);
    let at = testing::to_screen(h.state(), [350.0, 150.0]);
    h.hover_at(at);
    h.run_steps(2);
    let so = layer_id(h.state(), "SO").0;
    let pick = |h: &mut H| {
        let ctx = h.ctx.clone();
        let picked = crate::menus::invoke(h.state_mut(), &ctx, "layer.selectUnderCursor", Value::Null).unwrap();
        assert_eq!(picked["layer"], so, "the pointer is over SO");
        h.run_steps(2);
        selected(h.state())
    };
    assert_eq!(pick(&mut h), [""; 0], "the pixel filter hides SO");

    h.state_mut().ui.status_error = false;
    h.state_mut().ui.layer_filter = super::tests::filter(craft::layers::ui::filter::FilterBy::Objects, |f| f.name = "Bottom".into());
    assert_eq!(pick(&mut h), ["SO"]);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// Commands that run before the selection settles: the explicit pick stays, whatever ran before it, and a later command
/// that makes a hidden layer active does not profit from it.
#[test]
fn an_explicit_pick_stays_after_an_edit_in_the_same_frame() {
    let mut app = filtered("SO", smart());
    let top = layer_id(&app, "Top").0;
    app.run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    app.run("layer.select", json!({"layer": top})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["Top"]);

    app.run("layer.select", json!({"layer": top})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    settle(&mut app);
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));
}

/// A hidden layer that a command left selected is no pick of a `layer.select` that only adds to the selection or fails.
#[test]
fn a_pick_spares_no_hidden_layer_it_does_not_name() {
    let mut app = filtered("SO", smart());
    let so = layer_id(&app, "SO").0;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": so, "mode": "add"})).unwrap();
    assert_eq!(selected(&app).len(), 2);
    settle(&mut app);
    assert_eq!(selected(&app), ["SO"]);

    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": 999_999})).unwrap_err();
    settle(&mut app);
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));

    // A reference to the current layer changes nothing and names no layer.
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": {"ordinal": "Trgt"}})).unwrap();
    settle(&mut app);
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));
}

/// A toggle of the only selected layer keeps it selected, and names it.
#[test]
fn a_toggle_of_the_only_selected_layer_picks_it() {
    let mut app = filtered("SO", smart());
    app.run("layer.new.layer", json!({"name": "Made"})).unwrap();
    let made = layer_id(&app, "Made").0;
    app.run("layer.select", json!({"layer": made, "mode": "toggle"})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["Made"]);
}

/// Only the hidden layer nothing picked goes; the picked one stays, though the filter hides it too.
#[test]
fn a_picked_hidden_layer_stays_when_another_hidden_one_is_deselected() {
    let mut app = filtered("SO", smart());
    let top = layer_id(&app, "Top").0;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": top, "mode": "add"})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["Top"]);
}

/// A command that widens the selection keeps the hidden layer an earlier `layer.select` picked, and drops the others.
#[test]
fn a_picked_hidden_layer_stays_when_a_later_command_selects_more_layers() {
    // Select All Layers takes only the listed layers, so Select Linked Layers widens the selection here: Top and Bottom
    // are linked, and the filter hides both.
    let mut app = PhotocraftApp::new(document(), crate::Services::default());
    let top = layer_id(&app, "Top").0;
    let bottom = layer_id(&app, "Bottom").0;
    app.run("layer.select", json!({"layer": top})).unwrap();
    app.run("layer.select", json!({"layer": bottom, "mode": "toggle"})).unwrap();
    app.run("layer.linkLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": top})).unwrap();
    control(&mut app, "ui.set", json!({"layerFilter": smart()}));
    settle(&mut app);
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));

    app.run("layer.select", json!({"layer": top})).unwrap();
    app.run("layer.selectLinkedLayers", json!({})).unwrap();
    assert_eq!(selected(&app).len(), 2, "{:?}", selected(&app));
    settle(&mut app);
    assert_eq!(selected(&app), ["Top"]);
}

/// An automation policy that refuses the deselection leaves the layer selected; the next change without it deselects it.
#[test]
fn a_refused_deselection_is_tried_again_at_the_next_change() {
    let mut app = filtered("SO", smart());
    app.services.automation_authorize = Some(super::per_document_tests::no_selection_changes);
    control(&mut app, "engine.execute", json!({"command": "layer.new.layer", "params": {"name": "Made"}}));
    assert_eq!(selected(&app), ["Made"], "the policy refuses the deselection");

    app.services.automation_authorize = None;
    control(&mut app, "engine.execute", json!({"command": "layer.setProps", "params": {"opacity": 0.5}}));
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));
}

/// A pick waits with its document: another one that settles first does not drop it.
#[test]
fn an_explicit_pick_stays_when_another_document_settles_first() {
    let mut app = filtered("SO", smart());
    let top = layer_id(&app, "Top").0;
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    settle(&mut app);
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    app.run("layer.select", json!({"layer": top})).unwrap();
    app.run("document.activate", json!({"document": 1})).unwrap();
    settle(&mut app);
    app.run("document.activate", json!({"document": 0})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["Top"]);
}

/// Each document keeps what its filter left: another one shown in between hides nothing from the check.
#[test]
fn a_document_activated_in_the_same_frame_settles_too() {
    let mut app = filtered("SO", smart());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    settle(&mut app);
    app.run("document.activate", json!({"document": 0})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    settle(&mut app);
    assert!(selected(&app).is_empty(), "{:?}", selected(&app));
}

/// The filter deselects, not the user: the recorded action has no step for it.
#[test]
fn a_recorded_action_has_no_step_for_the_deselection() {
    let mut app = filtered("SO", smart());
    app.run("actions.record", json!({"name": "Add"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    settle(&mut app);
    assert!(selected(&app).is_empty());
    app.run("layer.new.layer", json!({})).unwrap();
    let stopped = app.run("actions.stop", json!({})).unwrap();
    assert_eq!(stopped["steps"], 2, "the two New Layer steps: {stopped}");
}

/// A layer step the filter redirects to a listed row is recorded as the step itself, which plays on any document, not as
/// a select of that layer by name.
#[test]
fn a_recorded_layer_step_keeps_the_navigation_command() {
    let mut app = filtered("Top", pixel());
    app.run("actions.record", json!({"name": "Steps"})).unwrap();
    let commands = ["layer.selectBelow", "layer.selectAbove", "layer.selectBottom", "layer.selectTop", "layer.addBelowToSelection"];
    for command in commands {
        app.run(command, json!({})).unwrap();
    }
    assert_eq!(selected(&app), ["Bottom", "Top"], "the steps went to the listed rows, past SO");
    app.run("actions.stop", json!({})).unwrap();
    let steps = &app.session.actions().list.actions()[0].steps;
    let recorded: Vec<(&str, &Value)> = steps.iter().map(|step| (step.command.as_str(), &step.params)).collect();
    let none = json!({});
    assert_eq!(recorded, commands.map(|command| (command, &none)));
}

/// The Objects type never changes the selection: a new layer that the filter does not list stays selected.
#[test]
fn nothing_is_deselected_under_the_objects_type() {
    use craft::layers::ui::filter::FilterBy;

    let mut app = filtered("Bottom", pixel());
    app.ui.layer_filter = super::tests::filter(FilterBy::Objects, |f| f.name = "Bottom".into());
    settle(&mut app);
    app.run("layer.new.layer", json!({"name": "Made"})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["Made"]);
}

/// The layer steps (⌥] / ⌥[, ⌥. / ⌥, and ⇧⌥] / ⇧⌥[) go to the listed rows: they pass a hidden layer instead of stopping on
/// it, wrap at the ends, and start from a hidden active layer.
#[test]
fn the_layer_steps_skip_the_layers_the_filter_hides() {
    // Top to bottom: Top, SO (hidden), Bottom, Background.
    let mut app = filtered("Top", pixel());
    let step = |app: &mut PhotocraftApp, command: &str| {
        app.run(command, json!({})).unwrap();
        settle(app);
        selected(app)
    };
    assert_eq!(step(&mut app, "layer.selectBelow"), ["Bottom"]);
    assert_eq!(step(&mut app, "layer.selectBelow"), ["Background"]);
    assert_eq!(step(&mut app, "layer.selectBelow"), ["Top"], "wraps");
    assert_eq!(step(&mut app, "layer.selectAbove"), ["Background"], "wraps");
    assert_eq!(step(&mut app, "layer.selectAbove"), ["Bottom"]);
    assert_eq!(step(&mut app, "layer.selectAbove"), ["Top"]);
    assert_eq!(step(&mut app, "layer.selectBottom"), ["Background"]);
    assert_eq!(step(&mut app, "layer.selectTop"), ["Top"]);

    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    assert_eq!(sorted(step(&mut app, "layer.addBelowToSelection")), ["Bottom", "Top"]);
    assert_eq!(sorted(step(&mut app, "layer.addBelowToSelection")), ["Background", "Bottom", "Top"]);
    assert_eq!(sorted(step(&mut app, "layer.addBelowToSelection")), ["Background", "Bottom", "Top"], "every listed row is selected");

    // A hidden layer picked by id is the active layer: the steps leave it for the nearest listed row.
    let so = layer_id(&app, "SO").0;
    app.run("layer.select", json!({"layer": so})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["SO"]);
    assert_eq!(step(&mut app, "layer.selectAbove"), ["Top"]);
    app.run("layer.select", json!({"layer": so})).unwrap();
    settle(&mut app);
    assert_eq!(step(&mut app, "layer.selectBelow"), ["Bottom"]);
}

/// The panel lists the layers inside a closed group under a Kind filter, so the layer steps reach them.
#[test]
fn the_layer_steps_reach_a_listed_layer_inside_a_closed_group() {
    // Top to bottom: the group G (hidden) with P2 and P1 inside, Top, SO (hidden), Bottom, Background.
    let mut app = PhotocraftApp::new(document(), crate::Services::default());
    for name in ["P1", "P2"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    let (p1, p2) = (layer_id(&app, "P1").0, layer_id(&app, "P2").0);
    app.run("layer.select", json!({"layer": p1})).unwrap();
    app.run("layer.select", json!({"layer": p2, "mode": "add"})).unwrap();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = layer_id(&app, "G").0;
    app.run("layer.setExpanded", json!({"layer": group, "expanded": false})).unwrap();
    let top = layer_id(&app, "Top").0;
    app.run("layer.select", json!({"layer": top})).unwrap();
    control(&mut app, "ui.set", json!({"layerFilter": pixel()}));
    settle(&mut app);
    assert_eq!(selected(&app), ["Top"]);
    for want in ["P1", "P2"] {
        app.run("layer.selectAbove", json!({})).unwrap();
        settle(&mut app);
        assert_eq!(selected(&app), [want]);
    }
    app.run("layer.selectBelow", json!({})).unwrap();
    settle(&mut app);
    assert_eq!(selected(&app), ["P1"]);
}
