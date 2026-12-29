//! #11969: with a Perspective Crop quad pending, a toolbar click on another tool asks "Crop the
//! image?" with Crop (the default), Cancel and Don't Crop, in that order on every platform (#14965).
//! Crop commits and switches, Don't Crop drops the quad and switches, Cancel keeps the tool and the quad. Without a
//! quad the click switches at once, as before.

use craft::host::target::Os;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;
use crate::canvas::testing::frame;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The quad's corners (TL, TR, BR, BL; document px), inside the 160 × 120 document.
const QUAD: [[f64; 2]; 4] = [[20.0, 15.0], [150.0, 20.0], [140.0, 110.0], [25.0, 100.0]];

/// The whole app over a 160 × 120 document with the Perspective Crop tool and no quad. 60 Hz frames, so two clicks fall
/// inside the double-click interval.
fn harness() -> App {
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        // The order of a prompt that doesn't keep its own differs here from the one below.
        craft::ui::testing::windows::set_os(&cc.egui_ctx, Os::Linux);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = false);
        app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
        app.ui.tool = Tool::PerspectiveCrop;
        app
    });
    h.run_steps(4);
    h
}

/// [`with_quad`] once the tool command an earlier click queued has run.
fn next_session(h: &mut App) {
    h.run_steps(4);
    with_quad(h.state_mut());
    h.run_steps(2);
}

/// The Perspective Crop tool with the quad pending, as three clicks and a drag would leave it.
fn with_quad(app: &mut PhotocraftApp) {
    app.ui.tool = Tool::PerspectiveCrop;
    app.canvas_tools.perspective.tool.set(Some(QUAD.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn size(app: &PhotocraftApp) -> (u32, u32) {
    let d = &app.session.active().unwrap().doc;
    (d.size.width, d.size.height)
}

/// The open "Crop the image?" prompt, if there is one.
fn prompt(app: &PhotocraftApp) -> Option<DialogId> {
    crate::dialogs::alerts::prompt_tagged::<SwitchTool>(app)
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

/// Answers the open prompt with `choice`, as its button does.
fn answer(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = prompt(app).expect("the prompt is open");
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Answers once the queued toolbar command has run (a person takes longer than a few frames to answer).
fn answer_with(h: &mut App, choice: &str) {
    h.run_steps(4);
    answer(h.state_mut(), choice);
    h.run_steps(2);
}

#[test]
fn a_toolbar_click_with_a_quad_asks_first_and_the_answer_decides() {
    let mut h = harness();
    click_tool(&mut h, "Brush Tool");
    assert!(prompt(h.state()).is_none(), "no quad: no question");
    assert_eq!(h.state().ui.tool, Tool::Brush, "the click switches at once");

    // CodeRabbit on #14785: a double-click only asks, once. It doesn't also fit the view behind the prompt.
    next_session(&mut h);
    let (before, zoom) = (steps(h.state()), h.state().ui.views[0].zoom);
    click_tool(&mut h, "Hand Tool");
    click_tool(&mut h, "Hand Tool");
    h.run_steps(2);
    assert!(prompt(h.state()).is_some(), "the prompt opens");
    assert_eq!((h.state().ui.tool, pending(h.state())), (Tool::PerspectiveCrop, true), "nothing switches yet");
    assert_eq!(h.state().ui.views[0].zoom, zoom, "the view is as it was");
    answer_with(&mut h, "cancel");
    assert!(prompt(h.state()).is_none());
    assert_eq!((h.state().ui.tool, pending(h.state()), steps(h.state())), (Tool::PerspectiveCrop, true, before), "Cancel keeps the tool and the quad");

    click_tool(&mut h, "Brush Tool");
    answer_with(&mut h, "alternate");
    assert_eq!((steps(h.state()), size(h.state())), (before, (160, 120)), "Don't Crop leaves the document");
    assert_eq!((h.state().ui.tool, pending(h.state())), (Tool::Brush, false), "drops the quad and switches");

    // #14965: the prompt draws the reference's order, and Enter crops.
    next_session(&mut h);
    click_tool(&mut h, "Eraser Tool");
    h.run_steps(3);
    // The options bar has its own Crop and Cancel buttons: the prompt's are the ones on Don't Crop's row.
    let row_y = h.get_by_role_and_label(Role::Button, "Don't Crop").rect().center().y;
    let mut row = ["Crop", "Cancel", "Don't Crop"].map(|label| {
        let on_row: Vec<_> = h.query_all_by_role_and_label(Role::Button, label).filter(|node| (node.rect().center().y - row_y).abs() < 2.0).collect();
        assert_eq!(on_row.len(), 1, "one {label} button in the prompt's row");
        (label, on_row[0].rect().center().x)
    });
    row.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(row.map(|(label, _)| label), ["Crop", "Cancel", "Don't Crop"], "the measured order");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(prompt(h.state()).is_none(), "Enter answers");
    assert_eq!(steps(h.state()), before + 1, "one history state");
    assert_ne!(size(h.state()), (160, 120), "the image was cropped");
    assert_eq!((h.state().ui.tool, pending(h.state())), (Tool::Eraser, false), "and the tool switches");
}

/// The toolbar's click also queues the tool's select command, which the prompt holds back once (eliets2 on #14785), and
/// the prompt asks about one document's quad (CodeRabbit on #14785).
#[test]
fn the_hold_takes_only_the_queued_command_and_the_answer_only_its_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    with_quad(&mut app);
    frame(&mut app);

    assert!(ask_before_switch(&mut app, Tool::Lasso));
    assert!(!holds(&mut app, Tool::Brush), "another tool's command is not held");
    assert!(holds(&mut app, Tool::Lasso), "the queued command still is");
    assert!(!holds(&mut app, Tool::Lasso), "and only once");
    answer(&mut app, "cancel");
    frame(&mut app);

    // A same-tool command from a menu, shortcut or automation right after the answer is not dropped.
    assert!(ask_before_switch(&mut app, Tool::Lasso));
    answer(&mut app, "cancel");
    frame(&mut app);
    assert!(prompt(&app).is_none());
    assert!(!holds(&mut app, Tool::Lasso), "no hold is left after the answer");

    // Another document is the active one by the time the prompt is answered.
    assert!(ask_before_switch(&mut app, Tool::Lasso));
    app.run("file.new", json!({"width": 90, "height": 70})).unwrap();
    frame(&mut app);
    assert!(!app.ui.status_error);
    let before = steps(&app);
    answer(&mut app, "proceed");
    frame(&mut app);
    assert_eq!((steps(&app), size(&app)), (before, (90, 70)), "nothing was cropped");
    assert_eq!(app.ui.tool, Tool::PerspectiveCrop, "and the tool stays");
    assert!(app.ui.status_error, "the refusal is reported");
}
