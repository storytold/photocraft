//! #11970: committing a Perspective Crop quad the crop can't use (crossing sides, no area) opens the reference
//! application's alert with Cancel (the default) and Don't Crop, instead of the engine's reason in the status bar.
//! Cancel keeps the quad for fixing, Don't Crop ends the session; neither touches the document. A convex quad still
//! commits as before.

use craft::ui::dialog::{DialogId, PromptChoice};
use egui_kittest::Harness;

use super::*;

type App = Harness<'static, Box<PhotocraftApp>>;

/// Top-right and bottom-right swapped: the sides cross.
const CROSSED: [[f64; 2]; 4] = [[20.0, 15.0], [140.0, 110.0], [150.0, 20.0], [25.0, 100.0]];
const CONVEX: [[f64; 2]; 4] = [[20.0, 15.0], [150.0, 20.0], [140.0, 110.0], [25.0, 100.0]];

/// The whole app over a 160 × 120 document with the Perspective Crop tool and `quad` pending.
fn harness(quad: [[f64; 2]; 4]) -> App {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = false);
        app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
        app.ui.tool = Tool::PerspectiveCrop;
        app
    });
    h.run_steps(4);
    h.state_mut().canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
    h.run_steps(2);
    h
}

fn steps(h: &App) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn size(h: &App) -> (u32, u32) {
    let d = &h.state().session.active().unwrap().doc;
    (d.size.width, d.size.height)
}

/// The open invalid-quad alert, if there is one.
fn alert(h: &App) -> Option<DialogId> {
    crate::dialogs::alerts::prompt_tagged::<InvalidQuad>(h.state())
}

/// Answers the prompt `id` with `choice`, as its button does.
fn answer(h: &mut App, id: DialogId, choice: PromptChoice) {
    let ctx = h.ctx.clone();
    let name = if choice == PromptChoice::Alternate { "alternate" } else { "proceed" };
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "choice", json!(name)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
}

/// Commits the pending quad, as Enter or the options bar's Commit does.
fn commit(h: &mut App) {
    apply(h.state_mut());
    h.run_steps(2);
}

#[test]
fn committing_a_crossed_quad_opens_the_alert() {
    let mut h = harness(CROSSED);
    let before = steps(&h);
    commit(&mut h);
    assert!(alert(&h).is_some(), "the alert opens");
    assert!(!h.state().ui.status_error, "no status-bar error as well: {}", h.state().ui.status);
    assert_eq!((pending(h.state()), steps(&h), size(&h)), (true, before, (160, 120)));
    // A second commit while it is up leaves the one alert.
    commit(&mut h);
    assert!(alert(&h).is_some());
}

#[test]
fn a_quad_without_area_gets_the_alert_too() {
    let mut h = harness([[50.0, 50.0]; 4]);
    commit(&mut h);
    assert!(alert(&h).is_some());
}

#[test]
fn cancel_keeps_the_quad_for_fixing() {
    let mut h = harness(CROSSED);
    let before = steps(&h);
    commit(&mut h);
    let id = alert(&h).expect("the alert is open");
    answer(&mut h, id, PromptChoice::Proceed);
    assert!(alert(&h).is_none());
    assert_eq!((h.state().ui.tool, pending(h.state()), steps(&h)), (Tool::PerspectiveCrop, true, before));
}

#[test]
fn dont_crop_ends_the_session_without_cropping() {
    let mut h = harness(CROSSED);
    let before = steps(&h);
    commit(&mut h);
    let id = alert(&h).expect("the alert is open");
    answer(&mut h, id, PromptChoice::Alternate);
    assert!(!pending(h.state()), "the session ended");
    assert_eq!((steps(&h), size(&h)), (before, (160, 120)), "the document is untouched");
}

#[test]
fn a_convex_quad_still_commits_without_an_alert() {
    let mut h = harness(CONVEX);
    let before = steps(&h);
    commit(&mut h);
    assert!(alert(&h).is_none());
    assert_eq!(steps(&h), before + 1);
    assert!(!pending(h.state()));
}

/// Answering the "Crop the image?" prompt with Crop on a quad the crop can't use opens the same alert, and keeps the
/// quad and the Perspective Crop tool.
#[test]
fn crop_on_the_switch_prompt_with_a_crossed_quad_opens_the_alert() {
    let mut h = harness(CROSSED);
    let before = steps(&h);
    assert!(ask_before_switch(h.state_mut(), Tool::Brush));
    h.run_steps(2);
    let id = crate::dialogs::alerts::prompt_tagged::<SwitchTool>(h.state()).expect("the prompt is open");
    answer(&mut h, id, PromptChoice::Proceed);
    assert!(alert(&h).is_some(), "the alert opens");
    assert_eq!((h.state().ui.tool, pending(h.state())), (Tool::PerspectiveCrop, true), "the tool and the quad stay");
    assert_eq!((steps(&h), size(&h)), (before, (160, 120)), "the document is untouched");
}
