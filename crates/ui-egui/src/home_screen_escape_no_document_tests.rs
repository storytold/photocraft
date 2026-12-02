//! #17624: Escape can leave Home for the empty workspace without changing the Home preference.

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

fn app(auto: Option<bool>) -> H {
    let mut session = photocraft_engine::Session::new();
    if let Some(auto) = auto {
        session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = auto);
    }
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default());
        app.background_jobs = false;
        app
    });
    h.run_steps(6);
    h
}

fn home(h: &mut H) -> bool {
    h.state_mut().home_screen_up()
}

fn escape(h: &mut H) {
    h.key_press(Key::Escape);
    h.run_steps(6);
}

fn click_home(h: &mut H) {
    h.query_all_by_label("Home").min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y)).expect("the Home control").click();
    h.run_steps(6);
}

fn assert_empty_workspace(h: &mut H) {
    assert!(!home(h));
    assert!(h.state().session.documents().is_empty());
    assert!(h.query_all_by_label_contains("Auto-Select").next().is_some(), "the options bar returns");
    assert!(h.query_all_by_label_contains("Move Tool").next().is_some(), "the toolbar returns");
    assert!(h.query_all_by_label_contains("Create a new layer").next().is_some(), "the panels return");
    assert!(h.query_all_by_label_contains("Drop an image or PSD anywhere").next().is_none(), "the Home content is gone");
}

#[test]
fn default_home_escapes_to_the_empty_workspace_and_the_home_button_can_return() {
    let mut h = app(None);
    assert!(h.state().session.prefs().general.auto_show_home_screen, "the default preference stays enabled");
    assert!(home(&mut h));
    let panels = h.state().ui.panels.clone();
    escape(&mut h);
    assert_empty_workspace(&mut h);
    assert_eq!(h.state().ui.panels, panels, "Home does not rewrite the panel preferences");
    click_home(&mut h);
    assert!(home(&mut h), "the options bar Home button opens Home with zero documents");
    escape(&mut h);
    assert_empty_workspace(&mut h);
    assert!(h.state().session.prefs().general.auto_show_home_screen);
}

#[test]
fn auto_show_off_still_allows_home_and_escape_without_changing_the_preference() {
    let mut h = app(Some(false));
    assert_empty_workspace(&mut h);
    click_home(&mut h);
    assert!(home(&mut h));
    escape(&mut h);
    assert_empty_workspace(&mut h);
    assert!(!h.state().session.prefs().general.auto_show_home_screen);
}

#[test]
fn closing_the_last_document_shows_home_again_after_an_empty_workspace_escape() {
    let mut h = app(None);
    escape(&mut h);
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    h.run_steps(6);
    assert!(!home(&mut h));
    h.state_mut().run("file.close", json!({"document": 0})).unwrap();
    h.run_steps(6);
    assert!(home(&mut h), "closing the last document starts at Home again");
}

#[test]
fn escape_over_an_open_document_returns_to_it_without_changing_it() {
    let mut h = app(None);
    h.state_mut().run("file.new", json!({"width": 8, "height": 8})).unwrap();
    h.run_steps(6);
    let doc = h.state().session.active().unwrap().doc.id;
    let history = h.state().session.active().unwrap().history.past_len();
    click_home(&mut h);
    assert!(home(&mut h));
    escape(&mut h);
    assert!(!home(&mut h));
    assert_eq!(h.state().session.active().unwrap().doc.id, doc);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}

#[test]
fn a_dialog_or_menu_escape_does_not_also_leave_home() {
    let mut h = app(None);
    crate::dialogs::alerts::alert(h.state_mut(), "Keep Home open");
    h.run_steps(4);
    assert!(h.state().dialog_open());
    escape(&mut h);
    assert!(home(&mut h), "the dialog owns its closing Escape");
    assert!(!h.state().dialog_open());
    h.get_by_label("File").click();
    h.run_steps(4);
    escape(&mut h);
    assert!(home(&mut h), "the menu owns its closing Escape");
    escape(&mut h);
    assert_empty_workspace(&mut h);
}

#[test]
fn a_focused_text_editor_keeps_its_escape_instead_of_leaving_home() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut text = String::from("Home field draft");
    let mut h = Harness::builder().with_context(app.ctx().clone()).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let ctx = ui.ctx().clone();
            let blocked = crate::canvas::start_screen::home_escape_blocked(app, &ctx);
            ui.add(egui::TextEdit::singleline(&mut text));
            crate::canvas::start_screen::escape_home(app, &ctx, blocked);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_role(egui::accesskit::Role::TextInput).click();
    h.run_steps(2);
    assert!(h.ctx.text_edit_focused(), "the editor owns focus before Escape");
    escape(&mut h);
    assert!(home(&mut h), "the field's Escape does not also dismiss Home");
}
