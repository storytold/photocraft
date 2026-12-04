//! #17692: Erase to History on a layer the History source of several layers doesn't hold. A plain
//! stroke erases, ⌥ meets the refusal's OK alert, and the stored option is kept.

use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_engine::retouch_cmds::LiveRetouch;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::control::{ControlRequest, Reply, handle};
use crate::state::Tool;

const MESSAGE: &str = photocraft_engine::retouch_cmds::ERASER_NO_MATCHING_LAYER;
type H = Harness<'static, Box<PhotocraftApp>>;

/// A white Background and an "Old" layer in the History source, then a red "Top" layer made after
/// it, active. With `one_layer` the source holds the Background only.
fn window(one_layer: bool, erase_to_history: bool) -> H {
    let mut h = Harness::builder().with_size(vec2(1000.0, 760.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        if !one_layer {
            app.run("layer.new.layer", json!({"name": "Old"})).unwrap();
        }
        let source = app.run("history.newSnapshot", json!({"name": "Source"})).unwrap()["snapshot"].as_u64().unwrap();
        app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("history.setSource", json!({"snapshot": source})).unwrap();
        app.ui.tool = Tool::Eraser;
        app.ui.tool_options.erase_to_history = erase_to_history;
        app.run("tools.setBrush", json!({"brush": {"size": 8, "hardness": 1.0, "opacity": 1.0, "flow": 1.0}})).unwrap();
        app.sync_views();
        app
    });
    h.run_steps(4);
    h
}

fn alpha_at(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3]
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn stroke(h: &mut H, mods: Modifiers) {
    tool_event(h.state_mut(), ToolEvent::Down { x: 20.0, y: 32.0, pressure: 1.0 }, mods);
    tool_event(h.state_mut(), ToolEvent::Move { x: 28.0, y: 32.0, pressure: 1.0 }, mods);
    tool_event(h.state_mut(), ToolEvent::Up { x: 28.0, y: 32.0 }, mods);
    h.run_steps(4);
}

fn dialogs(h: &mut H) -> Vec<Value> {
    let ctx = h.ctx.clone();
    let (request, _) = ControlRequest::new("ui.inspect", json!({}));
    match handle(h.state_mut(), &ctx, &request) {
        Reply::Done(value) => value["result"]["dialogs"].as_array().cloned().unwrap_or_default(),
        _ => panic!("inspection must reply immediately"),
    }
}

#[test]
fn the_engine_and_live_preview_refuse_a_layer_missing_from_a_source_of_several_layers() {
    let mut h = window(false, true);
    let history = history_len(h.state());
    let params = json!({"points": [[20, 32]], "size": 8, "target": "pixels", "eraseToHistory": true});
    let error = LiveRetouch::begin(&h.state().session, "paint.historyBrush", &params).err().expect("the live preview refuses");
    assert_eq!(error.to_string(), MESSAGE);
    let error = h.state_mut().session.execute("paint.historyBrush", params).unwrap_err();
    assert_eq!(error.to_string(), MESSAGE);
    assert!(alpha_at(h.state(), 20, 32) > 0.5, "nothing painted");
    assert_eq!(history_len(h.state()), history);
}

#[test]
fn a_plain_stroke_erases_while_the_source_has_no_matching_layer() {
    let mut h = window(false, true);
    assert!(crate::eraser_ui::history_layer_missing(h.state()));
    assert!(!crate::eraser_ui::erase_to_history(h.state()), "the option is off in effect");
    let history = history_len(h.state());
    stroke(&mut h, Modifiers::NONE);
    assert!(alpha_at(h.state(), 24, 32) < 0.5, "the stroke erased the red pixels");
    assert!(alpha_at(h.state(), 50, 10) > 0.5, "away from the stroke the layer keeps its pixels");
    assert_eq!(history_len(h.state()), history + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Eraser"));
    assert!(dialogs(&mut h).is_empty());
    assert!(h.state().ui.tool_options.erase_to_history, "the stored option is kept");
}

#[test]
fn an_alt_stroke_opens_the_alert_without_painting_whatever_the_option_stores() {
    for stored in [true, false] {
        let mut h = window(false, stored);
        let history = history_len(h.state());
        stroke(&mut h, Modifiers::ALT);
        let open = dialogs(&mut h);
        assert_eq!(open.len(), 1, "stored {stored}: one alert {open:?}");
        assert_eq!(open[0]["fields"]["message"], MESSAGE);
        assert!(alpha_at(h.state(), 24, 32) > 0.5, "stored {stored}: nothing erased");
        assert_eq!(history_len(h.state()), history, "stored {stored}: no history state");
        assert!(!h.state().ui.status_error, "the alert replaces the status-only refusal");
    }
}

#[test]
fn a_one_layer_source_still_restores_the_new_layer() {
    let mut h = window(true, true);
    assert!(!crate::eraser_ui::history_layer_missing(h.state()));
    assert!(crate::eraser_ui::erase_to_history(h.state()));
    stroke(&mut h, Modifiers::NONE);
    let st = h.state().session.active().unwrap();
    let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(24, 32);
    assert!(px[3] > 0.5 && px[1] > 0.5, "the white Background's pixels came back, not transparency: {px:?}");
    assert!(dialogs(&mut h).is_empty());
}
