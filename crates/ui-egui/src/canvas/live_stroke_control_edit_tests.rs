//! #17592: a document edit from the control channel (here `paint.stroke` on another layer) landing while a
//! mouse brush stroke is held must not hide the stroke's live preview until the release.

use egui::{Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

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
