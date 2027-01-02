//! A control request that would change the document or drive the pointer is refused while the person holds a
//! painting stroke, so the stroke lands as drawn (#17589, #17590, #17593). Reads still answer, and a stroke the
//! control channel itself drives keeps taking requests.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

use photocraft_doc::LayerId;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::control::{ControlRequest, ControlResponse};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 400 × 300 document with a white Background and an empty layer above it, which is the active one, the Brush
/// at 20 px, and a control channel. Returns the harness, the channel's sender, the empty layer's id and the
/// Background's.
fn harness() -> (H, Sender<ControlRequest>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let background = app.session.active().unwrap().active_layer.unwrap();
    let layer = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.run("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    // No Smoothing: these tests read where the stroke painted, and a smoothed stroke ends behind the pointer.
    app.run("tools.setBrush", json!({"brush": {"size": 20, "hardness": 1.0, "smoothing": {"enabled": false}}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let (tx, rx) = channel();
    let app = Box::new(app).with_control(rx);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app: &mut PhotocraftApp| {
            let ctx = ui.ctx().clone();
            if !ctx.fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, tx, layer, background)
}

/// Sends `method` over the control channel and runs it as the logic phase of a frame does.
fn send(h: &mut H, tx: &Sender<ControlRequest>, method: &str, params: Value) -> Receiver<ControlResponse> {
    let (req, reply) = ControlRequest::new(method, params);
    tx.send(req).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().drain_control(&ctx);
    reply
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// The screen points of a horizontal stroke across the canvas centre.
fn ends(h: &H) -> (Pos2, Pos2) {
    let c = h.state().last_canvas_rect.center();
    (c - vec2(80.0, 0.0), c + vec2(80.0, 0.0))
}

/// Presses at `a` and moves halfway to `b` with the mouse, leaving the button down.
fn begin(h: &mut H, a: Pos2, b: Pos2) {
    h.event(egui::Event::PointerMoved(a));
    h.run_steps(1);
    button(h, a, true);
    for i in 1..=4 {
        h.event(egui::Event::PointerMoved(a + (b - a) * (i as f32 / 8.0)));
        h.run_steps(1);
    }
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "the stroke is held");
}

/// Moves the rest of the way to `b` and releases there.
fn finish(h: &mut H, a: Pos2, b: Pos2) {
    for i in 5..=8 {
        h.event(egui::Event::PointerMoved(a + (b - a) * (i as f32 / 8.0)));
        h.run_steps(1);
    }
    button(h, b, false);
    h.run_steps(2);
}

/// The document point under screen point `p`.
fn doc_at(h: &H, p: Pos2) -> (i32, i32) {
    let d = crate::canvas::testing::view(h.state()).expect("the canvas has shown").to_doc(p);
    (d.x as i32, d.y as i32)
}

fn alpha(h: &H, layer: LayerId, at: (i32, i32)) -> f32 {
    let st = h.state().session.active().unwrap();
    st.doc.layer(layer).unwrap().surface().unwrap().rgba(at.0, at.1)[3]
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn refused(reply: &Receiver<ControlResponse>) -> String {
    let r = reply.try_recv().expect("the request is answered at once");
    assert_eq!(r["ok"], json!(false), "refused: {r}");
    r["error"].as_str().unwrap_or_default().to_string()
}

/// #17589: a selection sent while the stroke is held is refused, and the stroke is painted with its one history step.
#[test]
fn a_command_during_a_held_stroke_is_refused_and_the_stroke_paints() {
    let (mut h, tx, layer, _) = harness();
    let before = history(&h);
    let (a, b) = ends(&h);
    begin(&mut h, a, b);
    let reply = send(&mut h, &tx, "engine.execute", json!({"command": "select.rect", "params": {"x": 0, "y": 280, "width": 20, "height": 20}}));
    assert!(refused(&reply).contains("stroke"));
    finish(&mut h, a, b);
    let mid = doc_at(&h, a + (b - a) * 0.5);
    assert!(alpha(&h, layer, mid) > 0.9, "the stroke is painted");
    assert!(alpha(&h, layer, doc_at(&h, a + (b - a) * 0.8)) > 0.9, "past the point where the command came");
    assert_eq!(history(&h), before + 1, "one Brush Tool step");
    assert!(h.state().session.active().unwrap().doc.selection.is_none(), "no selection was made");
    // Once released, the same request runs.
    let reply = send(&mut h, &tx, "engine.execute", json!({"command": "select.rect", "params": {"x": 0, "y": 280, "width": 20, "height": 20}}));
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true));
}

/// #17590: selecting another layer during the stroke is refused, and the stroke lands on the layer it began on.
#[test]
fn a_layer_change_during_a_held_stroke_is_refused_and_the_stroke_keeps_its_layer() {
    let (mut h, tx, layer, background) = harness();
    assert_ne!(background, layer);
    let (a, b) = ends(&h);
    begin(&mut h, a, b);
    let reply = send(&mut h, &tx, "engine.execute", json!({"command": "layer.select", "params": {"layer": background.0}}));
    refused(&reply);
    let reply = send(&mut h, &tx, "ui.menu.invoke", json!({"id": "layer.new.layer"}));
    refused(&reply);
    finish(&mut h, a, b);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.active_layer, Some(layer));
    assert_eq!(st.doc.layers.len(), 2, "no layer was added");
    let mid = doc_at(&h, a + (b - a) * 0.5);
    assert!(alpha(&h, layer, mid) > 0.9, "the stroke is on the layer it began on");
    let px = h.state().session.active().unwrap().doc.layer(background).unwrap().surface().unwrap().rgba(mid.0, mid.1);
    assert_eq!(px, [1.0, 1.0, 1.0, 1.0], "the Background is untouched");
}

/// A press of the person's that shares its frame with an injected step still begins the person's stroke.
#[test]
fn a_press_sharing_its_frame_with_injected_input_begins_the_persons_stroke() {
    let (mut h, tx, _, background) = harness();
    let (a, _) = ends(&h);
    h.event(egui::Event::PointerMoved(a));
    h.run_steps(1);
    let _typed = send(&mut h, &tx, "ui.type", json!({"text": "q"}));
    assert!(!craft::ui::runtime::windows::WindowHost::of(&h.ctx).injected_idle(), "the step waits for the press's frame");
    button(&mut h, a, true);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "the stroke is held");
    let reply = send(&mut h, &tx, "engine.execute", json!({"command": "layer.select", "params": {"layer": background.0}}));
    assert!(refused(&reply).contains("stroke"));
}

/// #36109: pointer steps already queued when the person presses are withdrawn, so they neither join nor end the
/// person's stroke.
#[test]
fn queued_pointer_steps_do_not_join_or_end_the_persons_stroke() {
    let (mut h, tx, layer, _) = harness();
    let (a, b) = ends(&h);
    // Focus the canvas first so the next press does not change focus and trigger craft-libs' focus-change retarget;
    // the withdrawal must come from recording the person's stroke itself.
    let warm = a - vec2(0.0, 60.0);
    h.event(egui::Event::PointerMoved(warm));
    h.run_steps(1);
    button(&mut h, warm, true);
    button(&mut h, warm, false);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_none());

    h.event(egui::Event::PointerMoved(a));
    h.run_steps(1);
    let reply = send(
        &mut h,
        &tx,
        "ui.pointer",
        json!({"events": [{"kind": "down", "x": 20, "y": 250}, {"kind": "move", "x": 200, "y": 250}, {"kind": "up", "x": 380, "y": 250}]}),
    );
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true));
    assert!(!craft::ui::runtime::windows::WindowHost::of(&h.ctx).injected_idle(), "the pointer steps wait for the press's frame");
    button(&mut h, a, true);
    h.run_steps(6);
    assert!(h.state().canvas_tools.person_stroking(), "the injected up did not end the person's stroke");
    assert!(craft::ui::runtime::windows::WindowHost::of(&h.ctx).injected_idle(), "the queued pointer steps were withdrawn");
    finish(&mut h, a, b);
    assert_eq!(alpha(&h, layer, (200, 250)), 0.0, "nothing is painted at the injected points");
    assert!(alpha(&h, layer, doc_at(&h, a + (b - a) * 0.8)) > 0.9, "the person's stroke paints to release");
}

/// #17593: `ui.pointer` (and the other synthetic pointer methods) are refused while the person holds the stroke: the
/// injected points neither join nor end it.
#[test]
fn injected_pointer_input_during_a_held_stroke_is_refused() {
    let (mut h, tx, layer, _) = harness();
    let (a, b) = ends(&h);
    begin(&mut h, a, b);
    let reply = send(
        &mut h,
        &tx,
        "ui.pointer",
        json!({"events": [{"kind": "down", "x": 20, "y": 250}, {"kind": "move", "x": 200, "y": 250}, {"kind": "up", "x": 380, "y": 250}]}),
    );
    refused(&reply);
    let c = h.state().last_canvas_rect.center();
    let reply = send(&mut h, &tx, "ui.click", json!({"x": c.x, "y": c.y + 100.0}));
    refused(&reply);
    h.run_steps(4);
    finish(&mut h, a, b);
    assert!(alpha(&h, layer, (200, 250)) == 0.0, "nothing is painted at the injected points");
    assert!(alpha(&h, layer, doc_at(&h, a + (b - a) * 0.8)) > 0.9, "the person's stroke goes on past the injected input");
}

/// Reads answer during a held stroke, and a stroke the control channel drives itself still takes requests.
#[test]
fn reads_answer_during_a_held_stroke_and_an_injected_stroke_is_not_gated() {
    let (mut h, tx, layer, _) = harness();
    let (a, b) = ends(&h);
    begin(&mut h, a, b);
    for method in ["ui.inspect", "engine.commands", "jobs.list", "ui.menu.list"] {
        let reply = send(&mut h, &tx, method, json!({}));
        assert_eq!(reply.try_recv().unwrap()["ok"], json!(true), "{method}");
    }
    let reply = send(&mut h, &tx, "engine.execute", json!({"command": "document.inspect", "params": {}}));
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true), "an engine query answers");
    let reply = send(&mut h, &tx, "engine.execute", json!({"id": "document.inspect", "params": {}}));
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true), "an engine query named by its `id` alias answers too");
    let reply = send(&mut h, &tx, "engine.execute", json!({"id": "select.all", "params": {}}));
    assert!(refused(&reply).contains("select.all"), "a command named by `id` that changes the document is still refused");
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "and the stroke is still held");
    finish(&mut h, a, b);
    // An agent's own stroke, its press and its release in separate calls: a command between them runs.
    let reply = send(&mut h, &tx, "ui.pointer", json!({"events": [{"kind": "down", "x": 50, "y": 250}, {"kind": "move", "x": 150, "y": 250}]}));
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true));
    h.run_steps(6);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "the injected stroke is held");
    let reply = send(&mut h, &tx, "engine.execute", json!({"command": "tools.setColors", "params": {"foreground": "#ff0000"}}));
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true), "the agent's stroke does not gate its own requests");
    let reply = send(&mut h, &tx, "ui.pointer", json!({"events": [{"kind": "move", "x": 250, "y": 250}, {"kind": "up", "x": 250, "y": 250}]}));
    assert_eq!(reply.try_recv().unwrap()["ok"], json!(true));
    h.run_steps(6);
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_none());
    assert!(alpha(&h, layer, (100, 250)) > 0.9, "the injected stroke painted");
}

/// An agent's `jobs.cancel` is not held back by the person's stroke: refusing it would let the cancelled job land.
#[test]
fn a_job_cancel_during_a_held_stroke_is_not_refused() {
    let (mut h, tx, _, _) = harness();
    let (a, b) = ends(&h);
    begin(&mut h, a, b);
    let reply = send(&mut h, &tx, "jobs.cancel", json!({"job": 99999}));
    let r = reply.try_recv().expect("the request is answered at once");
    assert!(!r["error"].as_str().unwrap_or_default().contains("painting stroke"), "not the stroke refusal: {r}");
    assert!(crate::canvas::paint_tool::stroking(h.state()).is_some(), "the stroke is still held");
    finish(&mut h, a, b);
}
