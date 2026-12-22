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
}
