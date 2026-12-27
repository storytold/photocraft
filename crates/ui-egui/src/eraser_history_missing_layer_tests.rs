//! #17692: on a layer its history source lacks, from a source of two or more layers, the Eraser greys Erase to History
//! with its check mark kept, a plain stroke erases, and ⌥ opens an alert without an edit.

use egui::Modifiers;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 120x80 document whose History source holds `source_layers` layers (1: a blue layer alone; 2: a white Background
/// and a blue layer), then a red layer added after it and made active. The Eraser is picked with a hard 15 px brush.
fn app(source_layers: usize, stored: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let background = if source_layers == 1 { "transparent" } else { "white" };
    app.run("file.new", json!({"width": 120, "height": 80, "background": background})).unwrap();
    if source_layers > 1 {
        app.run("layer.new.layer", json!({"name": "Blue"})).unwrap();
    }
    app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layers.len(), source_layers);
    let snapshot = app.run("history.newSnapshot", json!({"name": "Source"})).unwrap()["snapshot"].as_u64().unwrap();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.ui.tool = Tool::Eraser;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run(
        "tools.setBrush",
        json!({"brush": {"size": 15, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "pressureSize": false, "smoothing": {"amount": 0.0}}}),
    )
    .unwrap();
    app.ui.tool_options.erase_to_history = stored;
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(2000.0, 160.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            super::members(app, ui, Tool::Eraser);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The Erase to History checkbox as the accessibility tree reads it: (enabled, checked).
fn checkbox(h: &H) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, "Erase to History");
    (!node.accesskit_node().is_disabled(), node.accesskit_node().toggled() == Some(Toggled::True))
}

fn rgba(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn stroke(app: &mut PhotocraftApp, modifiers: Modifiers, drag: bool) {
    tool_event(app, ToolEvent::Down { x: 50.0, y: 40.0, pressure: 1.0 }, modifiers);
    let end = if drag { 70.0 } else { 50.0 };
    if drag {
        tool_event(app, ToolEvent::Move { x: end, y: 40.0, pressure: 1.0 }, modifiers);
    }
    tool_event(app, ToolEvent::Up { x: end, y: 40.0 }, modifiers);
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _receiver) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        crate::control::Reply::Done(reply) => reply,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn the_checkbox_greys_with_its_stored_mark_and_comes_back_on_a_layer_the_source_holds() {
    for stored in [true, false] {
        let mut h = harness(app(2, stored));
        assert_eq!(checkbox(&h), (false, stored), "stored={stored}: greyed, the mark as stored");
        assert_eq!(h.state().ui.tool_options.erase_to_history, stored);
        // Undo removes the red layer's fill, then the layer: the blue layer, which the source holds, is active again.
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(4);
        assert_eq!(checkbox(&h), (true, stored), "stored={stored}: available again on a layer the source holds");
        assert_eq!(h.state().ui.tool_options.erase_to_history, stored);
    }
}

#[test]
fn plain_clicks_and_drags_erase_in_all_three_modes_with_either_stored_flag() {
    for mode in ["brush", "pencil", "block"] {
        for stored in [false, true] {
            for drag in [false, true] {
                let mut app = app(2, stored);
                app.ui.tool_options.eraser_mode = mode.into();
                let before = app.session.active().unwrap().history.past_len();
                assert!(rgba(&app, 50, 40)[3] > 0.99);
                stroke(&mut app, Modifiers::NONE, drag);
                assert!(rgba(&app, 50, 40)[3] < 0.01, "{mode}, stored={stored}, drag={drag}: erased to transparency");
                let st = app.session.active().unwrap();
                assert_eq!(st.history.past_len(), before + 1);
                assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
                assert!(app.framework.dialogs.open_dialogs().is_empty());
                assert!(!app.ui.status_error, "{}", app.ui.status);
                assert_eq!(app.ui.tool_options.erase_to_history, stored);
            }
        }
    }
}

#[test]
fn alt_clicks_and_drags_show_an_inspectable_alert_without_paint_or_history() {
    for mode in ["brush", "pencil", "block"] {
        for stored in [false, true] {
            for drag in [false, true] {
                let mut app = app(2, stored);
                app.ui.tool_options.eraser_mode = mode.into();
                let before = app.session.active().unwrap().doc.clone();
                let steps = app.session.active().unwrap().history.past_len();
                stroke(&mut app, Modifiers::ALT, drag);
                assert_eq!(app.session.active().unwrap().doc, before, "{mode}, stored={stored}, drag={drag}: nothing painted");
                assert_eq!(app.session.active().unwrap().history.past_len(), steps);
                let inspect = call(&mut app, "ui.inspect", json!({}));
                let dialogs = inspect["result"]["dialogs"].as_array().unwrap();
                assert_eq!(dialogs.len(), 1, "{mode}, stored={stored}, drag={drag}: {inspect}");
                let message = dialogs[0]["fields"]["message"].as_str().unwrap().to_lowercase();
                assert!(message.contains("history") && message.contains("no matching layer"), "{message}");
                assert_eq!(call(&mut app, "ui.dialog.confirm", json!({"dialog": dialogs[0]["id"]}))["ok"], true);
                assert!(app.framework.dialogs.open_dialogs().is_empty());
                assert_eq!(app.ui.tool_options.erase_to_history, stored);
            }
        }
    }
}

/// #12620's exception, unchanged: a source of one layer restores into a layer added after it.
#[test]
fn a_one_layer_source_keeps_the_option_and_restores_into_the_new_layer() {
    let mut h = harness(app(1, true));
    assert_eq!(checkbox(&h), (true, true));
    stroke(h.state_mut(), Modifiers::NONE, false);
    let [r, g, b, a] = rgba(h.state(), 50, 40);
    assert!(a > 0.99 && r < 0.5 && b > g && g > r, "restored from the blue source layer, not erased: {:?}", [r, g, b, a]);
    assert!(h.state().framework.dialogs.open_dialogs().is_empty());
}

/// A selection, and a mask target in Pencil mode, were not measured: they keep today's refusals, with no edit (the
/// command's status-bar error with a selection, #17709's alert for a mask of a layer the source lacks).
#[test]
fn a_selection_or_a_mask_target_in_pencil_mode_keeps_the_existing_refusal() {
    for case in ["selection", "mask"] {
        let mut app = app(2, true);
        match case {
            "selection" => {
                app.run("select.rect", json!({"x": 30, "y": 20, "width": 60, "height": 40})).unwrap();
            }
            _ => {
                app.run("layer.layerMask.revealAll", json!({})).unwrap();
                app.ui.mask_target = true;
                app.ui.tool_options.eraser_mode = "pencil".into();
            }
        }
        let before = app.session.active().unwrap().doc.clone();
        let steps = app.session.active().unwrap().history.past_len();
        stroke(&mut app, Modifiers::NONE, false);
        assert_eq!(app.session.active().unwrap().doc, before, "{case}: still refused");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{case}");
        if case == "selection" {
            assert!(app.ui.status_error, "{case}: the command's refusal remains");
            assert!(app.framework.dialogs.open_dialogs().is_empty());
        } else {
            assert_eq!(app.framework.dialogs.open_dialogs().len(), 1, "{case}: #17709's alert");
        }
        assert!(app.ui.tool_options.erase_to_history);
    }
}
