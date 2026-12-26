//! #18074: closing the document (File > Close, Ctrl+W) while a Perspective Crop quad is pending asks "Crop the image
//! before closing?" with Crop (the default), Cancel and Don't Crop, in that order on every platform (#21052). Crop
//! commits one "Perspective Crop" step and goes on to the unsaved-changes question, Don't Crop drops the quad and goes
//! on, Cancel keeps the document and the quad. Without a quad the close is as before.

use craft::host::target::Os;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::*;
use crate::canvas::testing::frame;

/// The quad's corners (TL, TR, BR, BL; document px), inside the 160 x 120 document.
const QUAD: [[f64; 2]; 4] = [[20.0, 15.0], [150.0, 20.0], [140.0, 110.0], [25.0, 100.0]];

fn set_quad(app: &mut PhotocraftApp) {
    app.canvas_tools.perspective.tool.set(Some(QUAD.map(|[x, y]| craft::behavior::kurbo::Point::new(x, y))));
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn size(app: &PhotocraftApp) -> (u32, u32) {
    let d = &app.session.active().unwrap().doc;
    (d.size.width, d.size.height)
}

fn prompt(app: &PhotocraftApp) -> Option<DialogId> {
    crate::dialogs::alerts::prompt_tagged::<CloseDocument>(app)
}

fn close(app: &mut PhotocraftApp, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "file.close", params).unwrap();
}

/// Answers the prompt `id` as its buttons do: the choice field, then confirm.
fn answer_to(app: &mut PhotocraftApp, id: DialogId, choice: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Answers the open "Crop the image before closing?".
fn answer_with(app: &mut PhotocraftApp, choice: &str) {
    let id = prompt(app).expect("the prompt is open");
    answer_to(app, id, choice);
}

fn documents(app: &PhotocraftApp) -> usize {
    app.session.documents().len()
}

/// #21052: the prompt draws the reference's order, Crop, Cancel, Don't Crop, on every platform, and Enter crops.
#[test]
fn a_close_with_a_quad_asks_first_cancel_keeps_it_and_enter_crops() {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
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
    let app = h.state_mut();
    assert!(!ask_before_close(app, "file.close", &json!({})), "no quad: no question");
    set_quad(app);
    app.ui.tool = Tool::Brush;
    assert!(!ask_before_close(app, "file.close", &json!({})), "another tool: no question");
    app.ui.tool = Tool::PerspectiveCrop;
    h.run_steps(2);

    let before = steps(h.state());
    let untouched = |app: &PhotocraftApp| {
        assert!(app.discard.is_none(), "the unsaved-changes question waits");
        assert_eq!((steps(app), size(app), documents(app), pending(app)), (before, (160, 120), 1, true));
    };
    // A second close while the prompt is up leaves the one prompt.
    for _ in 0..2 {
        close(h.state_mut(), json!({}));
        h.run_steps(2);
        assert!(prompt(h.state()).is_some(), "the prompt opens");
        untouched(h.state());
    }
    answer_with(h.state_mut(), "cancel");
    h.run_steps(2);
    assert!(prompt(h.state()).is_none(), "one prompt was up");
    untouched(h.state());

    close(h.state_mut(), json!({}));
    h.run_steps(2);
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
    let app = h.state();
    assert!(prompt(app).is_none(), "Enter answers");
    assert_eq!(steps(app), before + 1, "with Crop, in one history state");
    assert_ne!(size(app), (160, 120), "the image was cropped");
    assert!(!pending(app));
    assert!(app.discard.is_some(), "the unsaved-changes question follows");
    assert_eq!(documents(app), 1, "nothing closed yet");
}

/// The prompt asks about one document's quad: the answer finds it by the document, not by the tab index it had, and
/// changes nothing when another document is active by then.
#[test]
fn the_answer_goes_to_the_asked_document_only() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("file.new", json!({"width": 180, "height": 130})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::PerspectiveCrop;
    frame(&mut app);
    set_quad(&mut app);
    let before = steps(&app);
    close(&mut app, json!({"document": 1}));
    assert!(prompt(&app).is_some(), "the prompt opens for the active tab");
    // The first tab closes while the prompt is up: the asked document is now tab 0.
    app.run("file.close", json!({"document": 0})).unwrap();
    frame(&mut app);
    assert_eq!(documents(&app), 1);
    answer_with(&mut app, "alternate");
    frame(&mut app);
    assert!(!pending(&app), "Don't Crop drops the quad");
    assert_eq!((steps(&app), size(&app)), (before, (180, 130)), "and leaves the image");
    assert!(app.discard.is_some(), "the asked document is the one that closes: its unsaved-changes question follows");
    assert!(!app.ui.status_error, "no refusal for a stale index");

    let question = app.framework.dialogs.open_dialogs().last().expect("the question is open").id;
    answer_to(&mut app, question, "cancel");
    frame(&mut app);
    set_quad(&mut app);
    close(&mut app, json!({}));
    app.run("file.new", json!({"width": 90, "height": 70})).unwrap();
    frame(&mut app);
    let before = steps(&app);
    answer_with(&mut app, "proceed");
    frame(&mut app);
    assert_eq!((steps(&app), size(&app), documents(&app)), (before, (90, 70), 2), "nothing is cropped or closed");
    assert!(app.discard.is_none());
    assert!(app.ui.status_error, "the refusal is reported");
}
