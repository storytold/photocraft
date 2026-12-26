//! #30811: the Measurement Log's trash button asks before it deletes: Yes (Enter) deletes the selected rows and leaves
//! nothing selected, No (Escape) changes nothing, and "Don't show again" makes the next delete go at once. The
//! `measurementLog.delete` command does not ask, and Delete and Backspace are not handled by the panel.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::DeleteMeasurements;
use crate::app::framework::BuildApp;
use crate::theme::AppTheme;
use crate::tools::analysis::log_panel;
use crate::{PhotocraftApp, Services};
use craft::ui::dialog::StandardPrompt;

const RECORD: &str = "image.analysis.recordMeasurements";
const TRASH: &str = "Delete selected measurements";
type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with three ruler rows, the first two selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 160, "height": 120})).unwrap();
    app.run("image.analysis.selectDataPoints", json!({"ruler": ["label", "length"]})).unwrap();
    let ctx = app.ctx().clone();
    app.run("image.analysis.rulerTool", json!({"start": [10, 50], "end": [60, 50]})).unwrap();
    app.ui.tool = crate::state::Tool::Ruler;
    for _ in 0..3 {
        crate::menus::invoke(&mut app, &ctx, RECORD, json!({})).unwrap();
    }
    let ids = ids(&app);
    app.ui.analysis.log_selected = craft::behavior::Selection::new(ids[..2].to_vec(), Some(ids[1]), Some(ids[0]));
    app
}

fn ids(app: &PhotocraftApp) -> Vec<u64> {
    app.session.analysis.log.iter().map(|r| r.id).collect()
}

/// The panel with the dialogs over it.
fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_size(vec2(900.0, 500.0)).with_step_dt(1.0 / 60.0).build_app(
        move |ui, app| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                log_panel::body(app, ui);
            }
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h.run_steps(4);
    h
}

fn click_trash(h: &mut H) {
    h.get_by_role_and_label(Role::Button, TRASH).click();
    h.run_steps(4);
}

fn question(h: &H) -> Option<egui::Id> {
    crate::dialogs::alerts::prompt_tagged::<DeleteMeasurements>(h.state())
}

#[test]
fn the_trash_button_asks_first_and_deletes_nothing_yet() {
    let mut h = panel(app());
    let all = ids(h.state());
    click_trash(&mut h);
    assert!(question(&h).is_some(), "the question is open");
    let prompt = h.state().framework.dialogs.get::<StandardPrompt>().unwrap();
    let host = h.state().framework.host();
    assert_eq!(prompt.shown_message(host), "Delete the selected measurements?");
    assert_eq!(prompt.shown_paragraphs(host), ["This cannot be undone."]);
    let buttons: Vec<String> = prompt.shown_buttons(host).into_iter().map(|(_, label)| label).collect();
    assert_eq!(buttons, ["Yes", "No"]);
    assert_eq!(ids(h.state()), all);
    assert_eq!(h.state().ui.analysis.log_selected.items, all[..2].to_vec());
}

#[test]
fn enter_answers_yes_the_rows_go_and_nothing_stays_selected() {
    let mut h = panel(app());
    let all = ids(h.state());
    click_trash(&mut h);
    assert!(question(&h).is_some(), "asked first");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(question(&h).is_none());
    assert_eq!(ids(h.state()), vec![all[2]]);
    assert!(h.state().ui.analysis.log_selected.items.is_empty());
}

#[test]
fn escape_answers_no_and_changes_neither_the_log_nor_the_selection() {
    let mut h = panel(app());
    let all = ids(h.state());
    click_trash(&mut h);
    assert!(question(&h).is_some(), "asked first");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(question(&h).is_none());
    assert_eq!(ids(h.state()), all);
    assert_eq!(h.state().ui.analysis.log_selected.items, all[..2].to_vec());
}

#[test]
fn dont_show_again_makes_the_next_delete_go_at_once() {
    let mut h = panel(app());
    let ctx = h.ctx.clone();
    let all = ids(h.state());
    click_trash(&mut h);
    let id = question(&h).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    assert_eq!(ids(h.state()), vec![all[2]]);
    // The next delete does not ask.
    let rest = ids(h.state());
    h.state_mut().ui.analysis.log_selected = craft::behavior::Selection::new(rest.clone(), rest.last().copied(), rest.first().copied());
    h.run_steps(2);
    click_trash(&mut h);
    assert!(question(&h).is_none());
    assert!(ids(h.state()).is_empty());
}

/// Not asked: the command deletes at once, as today.
#[test]
fn the_command_does_not_ask() {
    let mut app = app();
    let all = ids(&app);
    app.run("measurementLog.delete", json!({"rows": [all[0]]})).unwrap();
    assert!(crate::dialogs::alerts::prompt_tagged::<DeleteMeasurements>(&app).is_none());
    assert_eq!(ids(&app), vec![all[1], all[2]]);
}

/// Not changed: the panel does not handle Delete and Backspace.
#[test]
fn the_delete_and_backspace_keys_keep_todays_behaviour() {
    let mut h = panel(app());
    let all = ids(h.state());
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        h.key_press(key);
        h.run_steps(3);
        assert!(question(&h).is_none(), "{key:?} asks nothing");
        assert_eq!(ids(h.state()), all, "{key:?} deletes nothing");
    }
}
