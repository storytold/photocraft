//! #11969: with a Perspective Crop quad pending, a toolbar click on another tool asks "Crop the
//! image?" with Crop (the default), Cancel and Don't Crop, in that order on every platform (#14965).
//! Crop commits and switches, Don't Crop drops the quad and switches, Cancel keeps the tool and the quad. Without a
//! quad the click switches at once, as before.

use craft::host::target::Os;
use craft::ui::dialog::{DialogId, PromptChoice, StandardPrompt};
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::control::{ControlRequest, Reply, handle};

type App = Harness<'static, Box<PhotocraftApp>>;

/// The quad's corners (TL, TR, BR, BL; document px), inside the 160 × 120 document.
const QUAD: [[f64; 2]; 4] = [[20.0, 15.0], [150.0, 20.0], [140.0, 110.0], [25.0, 100.0]];

/// The whole app over a 160 × 120 document with the Perspective Crop tool and, with `quad`, a quad pending, drawn as
/// `os` draws it. 60 Hz frames, so two clicks fall inside the double-click interval.
fn harness(quad: bool, os: Os) -> App {
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        craft::ui::testing::windows::set_os(&cc.egui_ctx, os);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = false);
        app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
        app.ui.tool = Tool::PerspectiveCrop;
        app
    });
    h.run_steps(4);
    if quad {
        set_quad(&mut h);
    }
    h
}

/// Gives the tool the pending quad, as three clicks and a drag would.
fn set_quad(h: &mut App) {
    let app = h.state_mut();
    app.canvas_tools.perspective.tool.set(Some(QUAD.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
    h.run_steps(2);
}

fn steps(h: &App) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn size(h: &App) -> (u32, u32) {
    let d = &h.state().session.active().unwrap().doc;
    (d.size.width, d.size.height)
}

/// The open "Crop the image?" prompt, if there is one.
fn prompt(h: &App) -> Option<DialogId> {
    crate::dialogs::alerts::prompt_tagged::<SwitchTool>(h.state())
}

/// A plain click on the rail button of the tool named `label`.
fn click_tool(h: &mut App, label: &str) {
    let at = h.query_all_by_label(label).rfind(|node| node.rect().width() >= 16.0).expect("the toolbar shows the tool").rect().center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
}

/// Answers the open prompt with `choice`, as its button does, once the queued toolbar command has run (a person takes
/// longer than a few frames to answer).
fn answer_with(h: &mut App, choice: PromptChoice) {
    h.run_steps(4);
    answer_now(h, choice);
}

/// Answers the open prompt at once, with no frames in between.
fn answer_now(h: &mut App, choice: PromptChoice) {
    let ctx = h.ctx.clone();
    let id = prompt(h).expect("the prompt is open");
    let name = match choice {
        PromptChoice::Proceed => "proceed",
        PromptChoice::Alternate => "alternate",
        _ => "cancel",
    };
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "choice", json!(name)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
}

fn quad_pending(h: &App) -> bool {
    pending(h.state())
}

#[test]
fn a_toolbar_click_with_a_quad_asks_first() {
    let mut h = harness(true, Os::Windows);
    click_tool(&mut h, "Brush Tool");
    assert!(prompt(&h).is_some(), "the prompt opens");
    assert_eq!((h.state().ui.tool, quad_pending(&h)), (Tool::PerspectiveCrop, true), "nothing switches yet");
    // Another click while it is up leaves the one prompt.
    click_tool(&mut h, "Brush Tool");
    assert!(prompt(&h).is_some());
    assert_eq!(h.state().ui.tool, Tool::PerspectiveCrop);
}

#[test]
fn without_a_quad_the_click_switches_at_once() {
    let mut h = harness(false, Os::Windows);
    click_tool(&mut h, "Brush Tool");
    assert!(prompt(&h).is_none());
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

#[test]
fn crop_commits_and_switches() {
    let mut h = harness(true, Os::Windows);
    let before = steps(&h);
    click_tool(&mut h, "Brush Tool");
    answer_with(&mut h, PromptChoice::Proceed);
    assert_eq!(steps(&h), before + 1, "one history state");
    assert_ne!(size(&h), (160, 120), "the image was cropped");
    assert_eq!((h.state().ui.tool, quad_pending(&h)), (Tool::Brush, false));
}

#[test]
fn dont_crop_drops_the_quad_and_switches() {
    let mut h = harness(true, Os::Windows);
    let before = steps(&h);
    click_tool(&mut h, "Brush Tool");
    answer_with(&mut h, PromptChoice::Alternate);
    assert_eq!((steps(&h), size(&h)), (before, (160, 120)), "the document is untouched");
    assert_eq!((h.state().ui.tool, quad_pending(&h)), (Tool::Brush, false));
}

#[test]
fn cancel_keeps_the_tool_and_the_quad() {
    let mut h = harness(true, Os::Windows);
    let before = steps(&h);
    click_tool(&mut h, "Brush Tool");
    answer_with(&mut h, PromptChoice::Cancel);
    assert!(prompt(&h).is_none());
    assert_eq!((h.state().ui.tool, quad_pending(&h), steps(&h)), (Tool::PerspectiveCrop, true, before));
}

/// #14965: the prompt draws the reference's order, Crop, Cancel, Don't Crop, on every platform, and Enter crops.
#[test]
fn the_buttons_read_crop_cancel_dont_crop_on_every_platform_and_enter_crops() {
    for os in [Os::Windows, Os::Mac, Os::Linux] {
        let mut h = harness(true, os);
        click_tool(&mut h, "Brush Tool");
        h.run_steps(3);
        // The options bar has its own Crop and Cancel buttons: the prompt's are the ones on Don't Crop's row.
        let row_y = h.get_by_role_and_label(Role::Button, "Don't Crop").rect().center().y;
        let x = |label: &str| {
            let on_row: Vec<_> = h.query_all_by_role_and_label(Role::Button, label).filter(|node| (node.rect().center().y - row_y).abs() < 2.0).collect();
            assert_eq!(on_row.len(), 1, "one {label} button in the prompt's row");
            on_row[0].rect().center().x
        };
        let mut row = [("Crop", x("Crop")), ("Cancel", x("Cancel")), ("Don't Crop", x("Don't Crop"))];
        row.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert_eq!(row.map(|(name, _)| name), ["Crop", "Cancel", "Don't Crop"], "{os:?}: the measured order");
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!(prompt(&h).is_none(), "{os:?}: Enter answers");
        assert_ne!(size(&h), (160, 120), "{os:?}: with Crop");
        assert_eq!(h.state().ui.tool, Tool::Brush, "{os:?}: and switches");
    }
}

/// Every other prompt keeps its platform's order: the fixed order is this prompt's alone.
#[test]
fn another_prompt_keeps_its_platform_order() {
    let order = |os: Os| {
        let mut h = harness(false, os);
        let prompt = StandardPrompt::custom("Another question?")
            .button(PromptChoice::Proceed, "Yes")
            .button(PromptChoice::Alternate, "No")
            .button(PromptChoice::Cancel, "Cancel");
        let _ = crate::dialogs::alerts::open_prompt(h.state_mut(), prompt);
        h.run_steps(3);
        let x = |label: &str| h.get_by_role_and_label(Role::Button, label).rect().center().x;
        let mut row = ["Yes", "No", "Cancel"].map(|label| (label, x(label)));
        row.sort_by(|a, b| a.1.total_cmp(&b.1));
        row.map(|(name, _)| name)
    };
    assert_eq!(order(Os::Windows), ["Yes", "No", "Cancel"], "Windows: the accepting button first, Cancel last");
    for os in [Os::Mac, Os::Linux] {
        assert_eq!(order(os), ["No", "Cancel", "Yes"], "{os:?}: the accepting button last, Cancel before it");
    }
}

#[test]
fn the_prompt_is_listed_and_answered_over_the_control_channel() {
    let mut h = harness(true, Os::Windows);
    let ctx = h.ctx.clone();
    assert!(ask_before_switch(h.state_mut(), Tool::Lasso));
    h.run_steps(2);
    let (inspect, _rx) = ControlRequest::new("ui.inspect", json!({}));
    let Reply::Done(inspect) = handle(h.state_mut(), &ctx, &inspect) else { panic!("ui.inspect replies at once") };
    let dialog = inspect["result"]["dialogs"].as_array().unwrap().last().cloned().expect("listed");
    let (set, _rx) = ControlRequest::new("ui.dialog.set", json!({"dialog": dialog["id"], "field": "choice", "value": "alternate"}));
    assert!(matches!(handle(h.state_mut(), &ctx, &set), Reply::Done(v) if v["ok"] == true));
    let (confirm, _rx) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": dialog["id"]}));
    assert!(matches!(handle(h.state_mut(), &ctx, &confirm), Reply::Done(v) if v["ok"] == true));
    h.run_steps(2);
    assert_eq!((h.state().ui.tool, quad_pending(&h)), (Tool::Lasso, false));
    // And ui.dialog.cancel keeps the session.
    let mut h = harness(true, Os::Windows);
    let ctx = h.ctx.clone();
    assert!(ask_before_switch(h.state_mut(), Tool::Lasso));
    h.run_steps(2);
    let id = prompt(&h).expect("open");
    let (cancel, _rx) = ControlRequest::new("ui.dialog.cancel", json!({"dialog": id.value()}));
    assert!(matches!(handle(h.state_mut(), &ctx, &cancel), Reply::Done(v) if v["ok"] == true));
    h.run_steps(2);
    assert_eq!((h.state().ui.tool, quad_pending(&h)), (Tool::PerspectiveCrop, true));
}

/// CodeRabbit on #14785: a double-click on the Hand or Zoom slot with a quad pending only asks. It doesn't also fit
/// the view or set 100 %, or switch the tool, behind the prompt.
#[test]
fn a_double_click_on_hand_or_zoom_only_asks() {
    for (label, tool) in [("Hand Tool", Tool::Hand), ("Zoom Tool", Tool::Zoom)] {
        let mut h = harness(true, Os::Windows);
        let zoom = h.state().ui.views.first().map(|v| v.zoom);
        click_tool(&mut h, label);
        click_tool(&mut h, label);
        h.run_steps(2);
        assert!(prompt(&h).is_some(), "{tool:?}: a prompt");
        assert_eq!(h.state().ui.tool, Tool::PerspectiveCrop, "{tool:?}: the tool waits for the answer");
        assert_eq!(h.state().ui.views.first().map(|v| v.zoom), zoom, "{tool:?}: the view is as it was");
    }
}

/// CodeRabbit on #14785: the prompt asks about one document's quad. When another document is the active one by the
/// time it is answered, the answer changes nothing in either document.
#[test]
fn an_answer_for_another_document_changes_nothing() {
    let mut h = harness(true, Os::Windows);
    click_tool(&mut h, "Brush Tool");
    assert!(prompt(&h).is_some());
    h.state_mut().run("file.new", json!({"width": 90, "height": 70})).unwrap();
    h.run_steps(2);
    let before = steps(&h);
    answer_with(&mut h, PromptChoice::Proceed);
    assert_eq!((steps(&h), size(&h)), (before, (90, 70)), "nothing was cropped");
    assert_eq!(h.state().ui.tool, Tool::PerspectiveCrop, "and the tool stays");
    assert!(h.state().ui.status_error, "the refusal is reported");
}

/// eliets2 on #14785: a tool command for another tool that runs before the queued toolbar command doesn't use up the
/// hold, so the queued command still waits for the answer.
#[test]
fn a_command_for_another_tool_leaves_the_hold_for_the_queued_one() {
    let mut h = harness(true, Os::Windows);
    assert!(ask_before_switch(h.state_mut(), Tool::Lasso));
    assert!(!holds(h.state_mut(), Tool::Brush), "another tool's command is not held");
    assert!(holds(h.state_mut(), Tool::Lasso), "the queued command still is");
    assert!(!holds(h.state_mut(), Tool::Lasso), "and only once");
}

/// eliets2 on #14785: once the prompt is answered the hold is gone, so a same-tool command from a menu, shortcut or
/// automation right after is not dropped.
#[test]
fn answering_the_prompt_clears_the_hold() {
    for choice in [PromptChoice::Cancel, PromptChoice::Alternate] {
        let mut h = harness(true, Os::Windows);
        assert!(ask_before_switch(h.state_mut(), Tool::Lasso));
        answer_now(&mut h, choice);
        assert!(!holds(h.state_mut(), Tool::Lasso), "{choice:?}: no hold is left after the answer");
    }
}
