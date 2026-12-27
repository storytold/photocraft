//! #27780: whatever makes a layer active that the Layers panel filter hides, or hides a selected one, leaves it
//! deselected, with the property rows greyed; undo brings the earlier selection back.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::layers_panel_nodes::{H, click, harness, layer_id};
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

fn control(h: &mut H, method: &str, params: Value) {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("{method} replies at once") };
    assert_eq!(reply["ok"], true, "{reply}");
}

/// The window with `active` selected, then `filter` on.
fn window(active: &str, filter: Value) -> H {
    let mut h = harness(document());
    let id = layer_id(h.state(), active).0;
    h.state_mut().run("layer.select", json!({"layer": id})).unwrap();
    control(&mut h, "ui.set", json!({"layerFilter": filter}));
    h.run_steps(4);
    assert_eq!(selected(h.state()), [active]);
    h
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

type Act = fn(&mut H);

#[test]
fn a_layer_the_filter_hides_is_not_selected_after_an_action_and_undo_selects_the_earlier_one() {
    let cases: [(&str, &str, Value, Act); 5] = [
        ("New Layer", "SO", smart(), |h| h.state_mut().run("layer.new.layer", json!({})).map(drop).unwrap()),
        ("Ctrl+G", "SO", smart(), |h| h.key_press_modifiers(Modifiers::COMMAND, Key::G)),
        ("Delete", "Top", pixel(), |h| h.state_mut().run("layer.delete", json!({})).map(drop).unwrap()),
        ("the eye", "Top", json!({"by": "attribute", "attribute": "visible"}), |h| {
            let eye = h.get_by_label("Visibility Top").rect().center();
            click(h, eye, Modifiers::NONE);
        }),
        ("a rename", "Top", json!({"by": "name", "name": "top"}), |h| h.state_mut().run("layer.setProps", json!({"name": "Zed"})).map(drop).unwrap()),
    ];
    for (case, active, filter, act) in cases {
        let mut h = window(active, filter);
        let steps = h.state().session.active().unwrap().history.past_len();
        act(&mut h);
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

#[test]
fn a_listed_new_layer_stays_selected() {
    let mut h = window("Top", pixel());
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    h.run_steps(4);
    let names = selected(h.state());
    assert!(names.len() == 1 && names[0] != "Top", "the copy is selected: {names:?}");
}

/// The next control request already sees the deselection, but one that picks a hidden layer by id keeps it, and editing
/// that layer does too.
#[test]
fn a_control_request_settles_at_once_and_may_pick_a_hidden_layer_by_id() {
    let mut h = window("SO", smart());
    control(&mut h, "engine.execute", json!({"command": "layer.new.layer", "params": {}}));
    assert!(selected(h.state()).is_empty());

    let top = layer_id(h.state(), "Top").0;
    control(&mut h, "engine.execute", json!({"command": "layer.select", "params": {"layer": top}}));
    control(&mut h, "engine.execute", json!({"command": "edit.fill", "params": {"color": "#00ff00"}}));
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Top"]);
}

/// The steps of an action work on the layer it made; the selection settles after the last one.
#[test]
fn an_action_finishes_on_the_layer_it_made() {
    let mut h = window("SO", smart());
    let steps = vec![ActionStep::new("layer.new.layer", json!({"name": "Made"})), ActionStep::new("edit.fill", json!({"color": "#00ff00"}))];
    h.state_mut().session.actions_mut().list.push(Action::new("Make", steps)).unwrap();
    let played = h.state_mut().run("actions.play", json!({"action": "Make"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    h.run_steps(4);
    let made = layer_id(h.state(), "Made");
    assert!(h.state().session.active().unwrap().doc.layer(made).unwrap().surface().unwrap().content_bounds().width() > 0);
    assert!(selected(h.state()).is_empty());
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

#[test]
fn select_layer_under_cursor_does_not_pick_a_hidden_layer() {
    let mut h = window("Bottom", pixel());
    let at = testing::to_screen(h.state(), [350.0, 150.0]);
    h.hover_at(at);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    let picked = crate::menus::invoke(h.state_mut(), &ctx, "layer.selectUnderCursor", Value::Null).unwrap();
    assert_eq!(picked["layer"], layer_id(h.state(), "SO").0, "the pointer is over SO");
    h.run_steps(2);
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));
}

/// Commands that run before the selection settles: the explicit pick stays, whatever ran before it, and a later command
/// that makes a hidden layer active does not profit from it.
#[test]
fn an_explicit_pick_stays_after_an_edit_in_the_same_frame() {
    let mut h = window("SO", smart());
    let top = layer_id(h.state(), "Top").0;
    h.state_mut().run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Top"]);

    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(4);
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));
}

/// A hidden layer that a command left selected is no pick of a `layer.select` that only adds to the selection or fails.
#[test]
fn a_pick_spares_no_hidden_layer_it_does_not_name() {
    let mut h = window("SO", smart());
    let so = layer_id(h.state(), "SO").0;
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": so, "mode": "add"})).unwrap();
    assert_eq!(selected(h.state()).len(), 2);
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["SO"]);

    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": 999_999})).unwrap_err();
    h.run_steps(4);
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));

    // A reference to the current layer changes nothing and names no layer.
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": {"ordinal": "Trgt"}})).unwrap();
    h.run_steps(4);
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));
}

/// A toggle of the only selected layer keeps it selected, and names it.
#[test]
fn a_toggle_of_the_only_selected_layer_picks_it() {
    let mut h = window("SO", smart());
    h.state_mut().run("layer.new.layer", json!({"name": "Made"})).unwrap();
    let made = layer_id(h.state(), "Made").0;
    h.state_mut().run("layer.select", json!({"layer": made, "mode": "toggle"})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Made"]);
}

/// Only the hidden layer nothing picked goes; the picked one stays, though the filter hides it too.
#[test]
fn a_picked_hidden_layer_stays_when_another_hidden_one_is_deselected() {
    let mut h = window("SO", smart());
    let top = layer_id(h.state(), "Top").0;
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": top, "mode": "add"})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Top"]);
}

/// A command that widens the selection keeps the hidden layer an earlier `layer.select` picked, and drops the others.
#[test]
fn a_picked_hidden_layer_stays_when_a_later_command_selects_more_layers() {
    // Select All Layers takes only the listed layers, so Select Linked Layers widens the selection here: Top and Bottom
    // are linked, and the filter hides both.
    let mut h = harness(document());
    let top = layer_id(h.state(), "Top").0;
    let bottom = layer_id(h.state(), "Bottom").0;
    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": bottom, "mode": "toggle"})).unwrap();
    h.state_mut().run("layer.linkLayers", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    control(&mut h, "ui.set", json!({"layerFilter": smart()}));
    h.run_steps(4);
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));

    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    h.state_mut().run("layer.selectLinkedLayers", json!({})).unwrap();
    assert_eq!(selected(h.state()).len(), 2, "{:?}", selected(h.state()));
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Top"]);
}

/// An automation policy that refuses the deselection leaves the layer selected; the next change without it deselects it.
#[test]
fn a_refused_deselection_is_tried_again_at_the_next_change() {
    let mut h = window("SO", smart());
    h.state_mut().services.automation_authorize = Some(super::per_document_tests::no_selection_changes);
    control(&mut h, "engine.execute", json!({"command": "layer.new.layer", "params": {"name": "Made"}}));
    assert_eq!(selected(h.state()), ["Made"], "the policy refuses the deselection");

    h.state_mut().services.automation_authorize = None;
    control(&mut h, "engine.execute", json!({"command": "layer.setProps", "params": {"opacity": 0.5}}));
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));
}

/// A pick waits with its document: another one that settles first does not drop it.
#[test]
fn an_explicit_pick_stays_when_another_document_settles_first() {
    let mut h = window("SO", smart());
    let top = layer_id(h.state(), "Top").0;
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    h.run_steps(4);
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.state_mut().run("layer.setProps", json!({"opacity": 0.5})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    h.state_mut().run("document.activate", json!({"document": 1})).unwrap();
    h.run_steps(4);
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Top"]);
}

/// Each document keeps what its filter left: another one shown in between hides nothing from the check.
#[test]
fn a_document_activated_in_the_same_frame_settles_too() {
    let mut h = window("SO", smart());
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    h.run_steps(4);
    h.state_mut().run("document.activate", json!({"document": 0})).unwrap();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(4);
    assert!(selected(h.state()).is_empty(), "{:?}", selected(h.state()));
}

/// The filter deselects, not the user: the recorded action has no step for it.
#[test]
fn a_recorded_action_has_no_step_for_the_deselection() {
    let mut h = window("SO", smart());
    h.state_mut().run("actions.record", json!({"name": "Add"})).unwrap();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(4);
    assert!(selected(h.state()).is_empty());
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let stopped = h.state_mut().run("actions.stop", json!({})).unwrap();
    assert_eq!(stopped["steps"], 2, "the two New Layer steps: {stopped}");
}

/// A layer step the filter redirects to a listed row is recorded as the step itself, which plays on any document, not as
/// a select of that layer by name.
#[test]
fn a_recorded_layer_step_keeps_the_navigation_command() {
    let mut h = window("Top", pixel());
    h.state_mut().run("actions.record", json!({"name": "Steps"})).unwrap();
    let commands = ["layer.selectBelow", "layer.selectAbove", "layer.selectBottom", "layer.selectTop", "layer.addBelowToSelection"];
    for command in commands {
        h.state_mut().run(command, json!({})).unwrap();
    }
    assert_eq!(selected(h.state()), ["Bottom", "Top"], "the steps went to the listed rows, past SO");
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let steps = &h.state().session.actions().list.actions()[0].steps;
    let recorded: Vec<(&str, &Value)> = steps.iter().map(|step| (step.command.as_str(), &step.params)).collect();
    let none = json!({});
    assert_eq!(recorded, commands.map(|command| (command, &none)));
}

/// Under Isolate Layers a new layer stays selected, as in the reference application.
#[test]
fn a_new_layer_stays_selected_while_layers_are_isolated() {
    let mut h = window("Top", json!({"by": "selected"}));
    h.state_mut().run("layer.new.layer", json!({"name": "Made"})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Made"]);
}

/// The Objects type never changes the selection: a new layer and a pick on the canvas that the filter does not list stay
/// selected, with no refusal message.
#[test]
fn nothing_is_deselected_under_the_objects_type() {
    use craft::layers::ui::filter::FilterBy;

    let mut h = window("Bottom", pixel());
    h.state_mut().ui.layer_filter = super::tests::filter(FilterBy::Objects, |f| f.name = "Bottom".into());
    h.run_steps(4);
    h.state_mut().run("layer.new.layer", json!({"name": "Made"})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Made"]);

    let at = testing::to_screen(h.state(), [350.0, 150.0]);
    h.hover_at(at);
    h.run_steps(2);
    let ctx = h.ctx.clone();
    let picked = crate::menus::invoke(h.state_mut(), &ctx, "layer.selectUnderCursor", Value::Null).unwrap();
    assert_eq!(picked["layer"], layer_id(h.state(), "SO").0, "the pointer is over SO");
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["SO"]);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// The layer steps (⌥] / ⌥[, ⌥. / ⌥, and ⇧⌥] / ⇧⌥[) go to the listed rows: they pass a hidden layer instead of stopping on
/// it, wrap at the ends, and start from a hidden active layer.
#[test]
fn the_layer_steps_skip_the_layers_the_filter_hides() {
    // Top to bottom: Top, SO (hidden), Bottom, Background.
    let mut h = window("Top", pixel());
    let step = |h: &mut H, command: &str| {
        h.state_mut().run(command, json!({})).unwrap();
        h.run_steps(4);
        selected(h.state())
    };
    assert_eq!(step(&mut h, "layer.selectBelow"), ["Bottom"]);
    assert_eq!(step(&mut h, "layer.selectBelow"), ["Background"]);
    assert_eq!(step(&mut h, "layer.selectBelow"), ["Top"], "wraps");
    assert_eq!(step(&mut h, "layer.selectAbove"), ["Background"], "wraps");
    assert_eq!(step(&mut h, "layer.selectAbove"), ["Bottom"]);
    assert_eq!(step(&mut h, "layer.selectAbove"), ["Top"]);
    assert_eq!(step(&mut h, "layer.selectBottom"), ["Background"]);
    assert_eq!(step(&mut h, "layer.selectTop"), ["Top"]);

    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    assert_eq!(sorted(step(&mut h, "layer.addBelowToSelection")), ["Bottom", "Top"]);
    assert_eq!(sorted(step(&mut h, "layer.addBelowToSelection")), ["Background", "Bottom", "Top"]);
    assert_eq!(sorted(step(&mut h, "layer.addBelowToSelection")), ["Background", "Bottom", "Top"], "every listed row is selected");

    // A hidden layer picked by id is the active layer: the steps leave it for the nearest listed row.
    let so = layer_id(h.state(), "SO").0;
    h.state_mut().run("layer.select", json!({"layer": so})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["SO"]);
    assert_eq!(step(&mut h, "layer.selectAbove"), ["Top"]);
    h.state_mut().run("layer.select", json!({"layer": so})).unwrap();
    h.run_steps(4);
    assert_eq!(step(&mut h, "layer.selectBelow"), ["Bottom"]);
}

/// The panel lists the layers inside a closed group under a Kind filter, so the layer steps reach them.
#[test]
fn the_layer_steps_reach_a_listed_layer_inside_a_closed_group() {
    // Top to bottom: the group G (hidden) with P2 and P1 inside, Top, SO (hidden), Bottom, Background.
    let mut h = harness(document());
    for name in ["P1", "P2"] {
        h.state_mut().run("layer.new.layer", json!({"name": name})).unwrap();
    }
    let (p1, p2) = (layer_id(h.state(), "P1").0, layer_id(h.state(), "P2").0);
    h.state_mut().run("layer.select", json!({"layer": p1})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": p2, "mode": "add"})).unwrap();
    h.state_mut().run("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = layer_id(h.state(), "G").0;
    h.state_mut().run("layer.setExpanded", json!({"layer": group, "expanded": false})).unwrap();
    let top = layer_id(h.state(), "Top").0;
    h.state_mut().run("layer.select", json!({"layer": top})).unwrap();
    control(&mut h, "ui.set", json!({"layerFilter": pixel()}));
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["Top"]);
    for want in ["P1", "P2"] {
        h.state_mut().run("layer.selectAbove", json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(selected(h.state()), [want]);
    }
    h.state_mut().run("layer.selectBelow", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(selected(h.state()), ["P1"]);
}
