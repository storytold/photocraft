//! #17592: a document edit from the control channel (here `paint.stroke` on another layer) landing while a
//! mouse brush stroke is held must not hide the stroke's live preview until the release.

use egui::{Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use photocraft_engine::color_cmds::ColorExt;
use serde_json::{Value, json};

use crate::app::framework::BuildApp as _;
use crate::lifecycle_tests::{answered, app_harness};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

fn canvas() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let bg = app.session.active().unwrap().doc.layers.iter().find(|l| l.name == "Background").expect("Background").id;
    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 10, "hardness": 1.0}})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 600.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 100.0];
    v.clear_pending();
    h.run_steps(2);
    h
}

fn live(h: &H) -> bool {
    let app = h.state();
    app.session.active_index().is_some_and(|idx| crate::canvas::strokes::live_stroke(app, idx).is_some())
}

#[test]
fn an_edit_on_another_layer_keeps_the_held_stroke_previewed() {
    let mut h = canvas();
    let from = crate::canvas::testing::to_screen(h.state(), [40.0, 100.0]);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=3 {
        h.event(egui::Event::PointerMoved(from + vec2(i as f32 * 20.0, 0.0)));
        h.run_steps(1);
    }
    assert!(live(&h), "the held stroke is previewed");
    let seed = h.state().live_stroke.as_ref().and_then(|l| l.seed);
    assert!(seed.is_some(), "a Brush stroke carries the seed its commit reuses");

    let other = h.state().session.active().unwrap().doc.layers.iter().find(|l| l.name != "Background").expect("second layer").id;
    h.state_mut().run("paint.stroke", json!({"layer": other.0, "points": [[300.0, 20.0], [340.0, 20.0]], "brush": {"size": 6}})).unwrap();
    h.run_steps(2);
    for i in 4..=6 {
        h.event(egui::Event::PointerMoved(from + vec2(i as f32 * 20.0, 0.0)));
        h.run_steps(1);
    }
    assert!(live(&h), "the preview still shows the stroke after the outside edit");
    let shown = h.state().live_stroke.as_ref().map(|l| l.damage_len());
    assert!(shown.is_some_and(|n| n > 1), "and it kept drawing the points held after the edit");
    assert_eq!(h.state().live_stroke.as_ref().and_then(|l| l.seed), seed, "the restarted preview keeps the seed that placed the dabs already shown");
}

/// The rebase is for Brush-style strokes only: a held Mixer Brush stroke is still dropped when an
/// outside edit moves the document on (its picked-up paint belongs to the old picture), before
/// `rebase_live_stroke` could restart it on the edited document.
#[test]
fn an_edit_during_a_held_mixer_stroke_still_drops_it() {
    let mut h = canvas();
    h.state_mut().ui.tool = crate::state::Tool::MixerBrush;
    h.run_steps(2);
    let from = crate::canvas::testing::to_screen(h.state(), [40.0, 100.0]);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=3 {
        h.event(egui::Event::PointerMoved(from + vec2(i as f32 * 20.0, 0.0)));
        h.run_steps(1);
    }
    assert!(live(&h), "the held Mixer stroke is previewed");

    let other = h.state().session.active().unwrap().doc.layers.iter().find(|l| l.name != "Background").expect("second layer").id;
    h.state_mut().run("paint.stroke", json!({"layer": other.0, "points": [[300.0, 20.0], [340.0, 20.0]], "brush": {"size": 6}})).unwrap();
    let steps = h.state().session.active().unwrap().history.past_len();
    h.run_steps(2);
    for i in 4..=6 {
        h.event(egui::Event::PointerMoved(from + vec2(i as f32 * 20.0, 0.0)));
        h.run_steps(1);
    }
    assert!(h.state().live_stroke.is_none(), "the stale Mixer preview is dropped, not restarted on the edited document");
    let to = from + vec2(120.0, 0.0);
    h.event(egui::Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "and the release commits nothing");
}

// #28505: a drag injected by automation previews under the automation gate. The release takes the preview's pixels,
// so without it the drag would write the mask level of a working gray that is a profile file, which automation may
// not read and a client's `paint.stroke` therefore does not use.

type Transport = std::sync::mpsc::Sender<crate::ControlRequest>;

fn allow(_: &str, _: &Value) -> photocraft_engine::Result<()> {
    Ok(())
}

/// A CMYK document with a layer mask targeted, the Eraser with a green background, and `gray` as the working gray.
fn erasing_a_mask(gray: &std::path::Path) -> (H, Transport) {
    let (mut h, transport) = app_harness(Services { automation_authorize: Some(allow), ..Default::default() }, 0);
    let app = h.state_mut();
    app.session.color_mut().settings.working_gray = gray.to_string_lossy().into_owned();
    app.run("file.new", json!({"width": 64, "height": 64, "mode": "cmyk", "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("tools.setColors", json!({"background": "#00c800"})).unwrap();
    app.ui.tool = Tool::Eraser;
    app.ui.mask_target = true;
    h.run_steps(4);
    (h, transport)
}

/// The mask's level in the middle of the dab at `at`.
fn level(h: &H, at: u8) -> f32 {
    let st = h.state().session.active().unwrap();
    let surface = photocraft_engine::channel_cmds::read_target_surface(&st.doc, st.active_layer, &json!({"target": "mask"})).unwrap();
    surface.sample_channel(at.into(), at.into(), 0)
}

fn pointer(h: &mut H, transport: &Transport, kinds: &[&str], at: u8) {
    let events: Vec<Value> = kinds.iter().map(|kind| json!({"kind": kind, "x": at, "y": at})).collect();
    let reply = answered(h, transport, "ui.pointer", json!({"events": events}));
    assert_eq!(reply["ok"], true, "{reply}");
    // The passes after the last step still have to paint and commit.
    h.run_steps(4);
}

fn execute(h: &mut H, transport: &Transport, command: &str, params: Value) {
    let reply = answered(h, transport, "engine.execute", json!({"command": command, "params": params}));
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn an_injected_eraser_drag_writes_the_level_a_clients_command_writes() {
    let dir = tempfile::tempdir().unwrap();
    let gray = dir.path().join("gray.icc");
    std::fs::write(&gray, craft::cms::Builtin::GrayGamma22.profile().to_bytes().as_slice()).unwrap();
    let (mut h, transport) = erasing_a_mask(&gray);

    execute(&mut h, &transport, "paint.stroke", json!({"points": [[8, 8]], "erase": true, "target": "mask"}));
    let client = level(&h, 8);
    h.state_mut().session.execute("paint.stroke", json!({"points": [[24, 24]], "erase": true, "target": "mask"})).unwrap();
    assert_ne!(level(&h, 24), client, "the user's own stroke reads the profile file, so the two levels tell apart");
    h.run_steps(2);

    pointer(&mut h, &transport, &["down", "up"], 40);
    assert_eq!(level(&h, 40), client, "an injected click");

    // An edit under the held button restarts the preview in a pass that carries no injected input.
    pointer(&mut h, &transport, &["down"], 56);
    let background = h.state().session.active().unwrap().doc.layers.iter().find(|l| l.name == "Background").unwrap().id;
    execute(&mut h, &transport, "paint.stroke", json!({"layer": background.0, "target": "pixels", "points": [[8, 56]]}));
    h.run_steps(2);
    assert!(h.state().live_stroke.is_some(), "the held stroke is previewed again");
    pointer(&mut h, &transport, &["up"], 56);
    assert_eq!(level(&h, 56), client, "a click held across an edit");
    assert!(h.state().session.authorize.is_none(), "the gate does not stay on the session");
}

/// A press of the person's that shares its frame with an injected step is still theirs: the preview, and so the
/// release, reads the profile file.
#[test]
fn a_persons_press_sharing_its_frame_with_injected_input_writes_the_persons_level() {
    let dir = tempfile::tempdir().unwrap();
    let gray = dir.path().join("gray.icc");
    std::fs::write(&gray, craft::cms::Builtin::GrayGamma22.profile().to_bytes().as_slice()).unwrap();
    let (mut h, transport) = erasing_a_mask(&gray);
    execute(&mut h, &transport, "paint.stroke", json!({"points": [[8, 8]], "erase": true, "target": "mask"}));
    let client = level(&h, 8);
    h.run_steps(2);

    let click = |h: &mut H, doc: f64, injected_step: bool| {
        let at = crate::canvas::testing::to_screen(h.state(), [doc, doc]);
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(1);
        if injected_step {
            // F19 has no binding: the step only has to be there.
            let (req, _reply) = crate::ControlRequest::new("ui.key", json!({"key": "F19"}));
            let ctx = h.ctx.clone();
            let _ = crate::control::handle(h.state_mut(), &ctx, &req);
            assert!(!craft::ui::runtime::windows::WindowHost::of(&ctx).injected_idle(), "the step waits for the press's frame");
        }
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(4);
        }
    };
    click(&mut h, 24.0, false);
    assert_ne!(level(&h, 24), client, "the person's own click reads the profile file, so the two levels tell apart");
    click(&mut h, 40.0, true);
    // Within a level or two of rounding: the old level is far off.
    let (shared, alone) = (level(&h, 40), level(&h, 24));
    assert!((shared - alone).abs() < 0.01, "alone {alone}, sharing its frame {shared}");
}
