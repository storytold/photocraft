//! #31288: Window › Content Credentials (Beta) opens a panel that says whether the active document has Content
//! Credentials on, with a button that turns them on through `file.setContentCredentials`.

use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::json;

use super::content_credentials::PANEL;
use super::{panel_docking, registry};
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

pub(super) type H = Harness<'static, Box<PhotocraftApp>>;

pub(super) const OPEN: &str = "window.panel.contentCredentials";
pub(super) const TITLE: &str = "Content Credentials (Beta)";
pub(super) const COMMAND: &str = "file.setContentCredentials";
pub(super) const ENABLE: &str = "Enable Content Credentials";
pub(super) const DISABLE: &str = "Disable Content Credentials";
pub(super) const VERIFY: &str = "Go to Verify";
const NO_DOCUMENT: &str = "Open a document to see its Content Credentials.";
const OFF: &str = "Content Credentials are off for this document.";
const ON: &str = "Content Credentials are on for this document.";
const NOT_SAVED_YET: &str = "Saved files don't carry them yet.";
const HELD: &str = "Finish or cancel the running operation first.";

/// The app over `services` with a document per name, the last one active, and the panel open.
pub(super) fn app(services: Services, documents: &[&str]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    // Without a document the Home screen would cover the panels.
    app.session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
    for name in documents {
        app.run("file.new", json!({"width": 64, "height": 48, "name": name})).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, OPEN, json!({})).unwrap();
    // It lies under the panel and would take a click meant for it.
    app.ui.panels.context_task_bar = false;
    app
}

pub(super) fn harness(documents: &[&str]) -> H {
    let mut h = app_harness(app(Services::default(), documents));
    h.run_steps(8);
    h
}

pub(super) fn panel(h: &H) -> Node<'_> {
    h.get_by_role_and_label(Role::TabPanel, TITLE)
}

pub(super) fn open_menu(h: &mut H) {
    panel(h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
}

/// The open panel menu's entries from top to bottom, with whether each is enabled.
pub(super) fn entries(h: &H) -> Vec<(String, bool)> {
    let menu = h.query_all_by_role(Role::Menu).find(|menu| menu.query_by_label(VERIFY).is_some()).expect("the panel menu is open");
    menu.children_recursive()
        .filter(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio))
        .map(|node| (node.accesskit_node().label().unwrap_or_default().to_string(), !node.accesskit_node().is_disabled()))
        .collect()
}

/// Opens the panel menu, picks `entry` and lets it run.
pub(super) fn pick(h: &mut H, entry: &str) {
    open_menu(h);
    h.get_by_role_and_label(Role::MenuItem, entry).click();
    h.run_steps(12);
}

/// The commands of the panel menu's own rows, in order: Disable, Preferences, Go to Verify, Provide Feedback.
pub(super) fn commands(app: &PhotocraftApp) -> Vec<CommandRef> {
    let entry = registry::entry(PANEL).expect("the panel is registered");
    (entry.rows)(app).iter().filter_map(panel_docking::panel_row_command).cloned().collect()
}

pub(super) fn flags(app: &PhotocraftApp) -> Vec<bool> {
    app.session.documents().iter().map(|st| st.doc.content_credentials).collect()
}

pub(super) fn history(app: &PhotocraftApp) -> Vec<usize> {
    app.session.documents().iter().map(|st| st.history.entries().len()).collect()
}

fn says(h: &H, text: &str) -> bool {
    panel(h).query_by_label(text).is_some()
}

fn button(h: &H) -> Option<Node<'_>> {
    panel(h).query_by_role_and_label(Role::Button, ENABLE)
}

/// Every name the panel's nodes carry.
fn names(h: &H) -> Vec<String> {
    panel(h).children_recursive().filter_map(|node| node.accesskit_node().label()).map(|label| label.to_string()).collect()
}

#[test]
fn the_window_row_sits_between_color_and_glyphs_and_toggles_the_panel() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let ctx = app.ctx().clone();
    let checked = |app: &PhotocraftApp| {
        let rows = crate::menus::menu_rows(app);
        let window: Vec<&str> = rows.iter().filter(|row| row.path == ["Window"]).map(|row| row.command.id.as_str()).collect();
        let at = window.iter().position(|id| *id == OPEN).expect("the row is in the Window menu");
        assert_eq!((window[at - 1], window[at + 1]), ("window.panel.color", "window.panel.glyphs"));
        let row = crate::menus::row(&rows, OPEN).unwrap();
        assert_eq!(rows.iter().filter(|row| row.command.id == OPEN).count(), 1);
        assert_eq!(&*row.label, TITLE);
        assert!(row.enabled && row.shortcut.is_none());
        row.kind.checked()
    };
    assert!(!panel_docking::is_front(&app, PANEL));
    assert_eq!(checked(&app), Some(false));
    for open in [true, false, true] {
        crate::menus::invoke(&mut app, &ctx, OPEN, json!({})).unwrap();
        assert_eq!(panel_docking::is_front(&app, PANEL), open);
        assert_eq!(checked(&app), Some(open));
    }
}

#[test]
fn the_panel_is_closed_in_every_built_in_workspace_and_its_tab_says_beta() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let id = PANEL.to_owned();
    for name in ["Essentials", "Core Tools", "Photography", "Painting", "Graphic and Web", "Pixel Art", "Motion"] {
        let workspace = registry::preset(name);
        assert!(!workspace.layout().contains(&id), "{name} does not show it");
        assert!(workspace.hidden().iter().any(|(panel, _)| *panel == id), "{name} can reopen it");
    }
    let fresh = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert!(!panel_docking::is_shown(&fresh, PANEL));

    let h = harness(&["doc"]);
    assert!(panel_docking::is_shown(h.state(), PANEL));
    assert!(h.query_by_role_and_label(Role::TabPanel, TITLE).is_some(), "the open panel's tab reads {TITLE}");
}

#[test]
fn without_a_document_the_body_asks_to_open_a_file() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let h = harness(&[]);
    assert!(says(&h, NO_DOCUMENT));
    assert!(button(&h).is_none(), "nothing to turn on");
    assert!(!says(&h, OFF) && !says(&h, ON));
}

#[test]
fn with_the_flag_off_the_button_turns_content_credentials_on_through_the_command() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    assert!(says(&h, OFF), "{:?}", names(&h));
    assert!(names(&h).iter().any(|name| name.starts_with("Content Credentials record")), "a short explanation: {:?}", names(&h));
    let before = history(h.state());
    assert_eq!(flags(h.state()), [false]);
    button(&h).expect("the button").click();
    h.run_steps(8);
    assert_eq!(flags(h.state()), [true]);
    assert_eq!(history(h.state()), before, "no history state");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    // Automation turns them on with the same command.
    let mut other = app(Services::default(), &["doc"]);
    assert_eq!(other.run(COMMAND, json!({"enabled": true})).unwrap()["contentCredentials"], true);
    assert_eq!(flags(&other), [true]);
}

#[test]
fn with_the_flag_on_the_body_says_so_and_that_saved_files_do_not_carry_them_yet() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    assert!(!says(&h, ON) && !says(&h, NOT_SAVED_YET));
    h.state_mut().run(COMMAND, json!({"enabled": true})).unwrap();
    h.run_steps(8);
    assert!(says(&h, ON) && says(&h, NOT_SAVED_YET), "{:?}", names(&h));
    assert!(button(&h).is_none() && !says(&h, OFF), "the button is gone");
}

#[test]
fn the_body_follows_the_active_document_and_the_flag() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["docA", "docB"]);
    let ctx = h.ctx.clone();
    h.state_mut().run(COMMAND, json!({"document": 0, "enabled": true})).unwrap();
    h.run_steps(8);
    assert!(says(&h, OFF) && button(&h).is_some(), "docB is active and has them off");

    crate::menus::invoke(h.state_mut(), &ctx, "window.document.0", json!({})).unwrap();
    h.run_steps(8);
    assert_eq!(h.state().session.active_index(), Some(0));
    assert!(says(&h, ON) && button(&h).is_none(), "docA has them on");

    // Something else turns them off: an automation request that names the document.
    h.state_mut().run(COMMAND, json!({"document": 0, "enabled": false})).unwrap();
    h.run_steps(8);
    assert!(says(&h, OFF) && button(&h).is_some());

    for _ in 0..2 {
        h.state_mut().run("file.close", json!({"save": false})).unwrap();
    }
    h.run_steps(8);
    assert!(h.state().session.documents().is_empty());
    assert!(says(&h, NO_DOCUMENT) && button(&h).is_none());
}

/// A free transform holds the setting, as it greys the document tab menu's entry (#27779).
#[test]
fn the_button_is_greyed_while_a_free_transform_is_open() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    let ctx = h.ctx.clone();
    let greyed = |h: &H| button(h).expect("the button").accesskit_node().is_disabled();
    assert!(!greyed(&h));
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": [1.0, 0.0, 0.0, 1.0]})).unwrap();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the box is open");
    assert!(greyed(&h));
    assert!(says(&h, "Commit or cancel the transform first"), "the reason is a line of text, as a greyed button takes no focus: {:?}", names(&h));
    assert_eq!(flags(h.state()), [false]);
}

/// Something that holds `file.setContentCredentials` without being a transform box: the button and the menu's Disable
/// row grey, the panel says why, and both come back when it ends.
fn held_by(reason: &str, start: fn(&mut H), stop: fn(&mut H)) {
    let greyed = |h: &H| button(h).expect("the button").accesskit_node().is_disabled();
    // The flag off: the button.
    let mut h = harness(&["doc"]);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    assert!(!greyed(&h) && !says(&h, reason));
    start(&mut h);
    let said: usize = (0..6)
        .map(|_| {
            h.run_steps(1);
            craft::ui::runtime::frame::take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == reason).count()
        })
        .sum();
    assert_eq!(said, 1, "the reason is announced once when the hold begins");
    assert!(greyed(&h), "the button is greyed");
    assert!(says(&h, reason), "the reason of this hold is text: {:?}", names(&h));
    stop(&mut h);
    h.run_steps(6);
    assert!(!greyed(&h) && !says(&h, reason), "the button is back");
    // The flag on: the menu's Disable row.
    h.state_mut().run(COMMAND, json!({"enabled": true})).unwrap();
    h.run_steps(6);
    start(&mut h);
    h.run_steps(6);
    assert!(says(&h, reason), "with the setting on the reason is text too: {:?}", names(&h));
    open_menu(&mut h);
    let held: Vec<(String, bool)> = entries(&h).into_iter().filter(|(label, _)| label == DISABLE).collect();
    assert_eq!(held, [(DISABLE.to_owned(), false)], "Disable is greyed");
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    stop(&mut h);
    h.run_steps(6);
    open_menu(&mut h);
    assert!(entries(&h).iter().any(|(label, enabled)| label == DISABLE && *enabled), "Disable is back");
}

pub(super) fn compare(h: &mut H, on: bool) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::canvas::compare_split::COMMAND, json!({"on": on})).unwrap();
    assert_eq!(crate::canvas::compare_split::on(h.state()), on);
}

#[test]
fn the_button_and_the_disable_row_are_greyed_while_comparing_with_the_original() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    held_by(&crate::canvas::compare_split::refusal(), |h| compare(h, true), |h| compare(h, false));
}

#[test]
fn the_button_and_the_disable_row_are_greyed_while_remove_strokes_wait() {
    use crate::canvas::{ToolEvent, testing, tool_event};
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    held_by(
        "Apply or reset the Remove strokes first",
        |h| {
            let app = h.state_mut();
            app.ui.tool = crate::state::Tool::Remove;
            app.ui.tool_options.remove_after_each_stroke = false;
            testing::shown(app);
            for y in [20.0, 40.0] {
                tool_event(app, ToolEvent::Down { x: 12.0, y, pressure: 1.0 }, egui::Modifiers::NONE);
                tool_event(app, ToolEvent::Up { x: 40.0, y }, egui::Modifiers::NONE);
            }
            assert!(crate::retouch_ui::bar::strokes_wait(app), "strokes wait");
        },
        |h| {
            crate::retouch_ui::remove_pending_cancel(h.state_mut());
            assert!(!crate::retouch_ui::bar::strokes_wait(h.state()), "the strokes are gone");
        },
    );
}

/// The document tab menu's entry follows the command: greyed by the comparison for the active document, not for another.
#[test]
fn the_tab_menu_entry_is_greyed_by_the_comparison_for_the_active_document_only() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["a", "b"]);
    let ids: Vec<_> = h.state().session.documents().iter().map(|st| st.doc.id).collect();
    let active = h.state().session.active().unwrap().doc.id;
    let other = *ids.iter().find(|id| **id != active).unwrap();
    assert!(!crate::canvas::tabs::credentials_busy(h.state(), active));
    compare(&mut h, true);
    assert!(crate::canvas::tabs::credentials_busy(h.state(), active), "greyed while comparing");
    assert!(!crate::canvas::tabs::credentials_busy(h.state(), other), "another document's entry is not held by it");
}

/// A background job on the document holds the setting: the panel's state says busy while it runs and free once it
/// landed. (A frame would land a job this small before the panel is looked at, so the state is read directly.)
#[test]
fn a_job_on_the_document_holds_the_setting_until_it_lands() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(!super::content_credentials::busy(app), "nothing runs");
    let idle = super::content_credentials::holds(app);
    app.background_jobs = true;
    crate::menus::invoke(app, &ctx, "filter.blur.gaussianBlur", json!({"radius": 8.0})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    let job = app.session.job_on(doc).expect("the blur runs as a background job").id;
    assert!(super::content_credentials::busy(app), "the job holds the setting");
    let running = super::content_credentials::holds(app);
    assert_ne!(running, idle, "what the panel's key holds changes when the job starts");
    app.session.wait_job(job).unwrap();
    crate::jobs_ui::tick(app, &ctx);
    assert!(app.session.job_on(doc).is_none(), "the job landed");
    assert!(!super::content_credentials::busy(app), "the setting is free again");
    assert_eq!(super::content_credentials::holds(app), idle, "and is back when it lands");
}

#[test]
fn the_panel_menu_starts_with_tab_group_and_ends_with_close_and_close_tab_group() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    assert!(registry::entry(PANEL).unwrap().closing_rows_only);
    open_menu(&mut h);
    let on = |label: &str| (label.to_owned(), true);
    let own = |disable: bool| [(DISABLE.to_owned(), disable), on("Preferences"), on(VERIFY), on("Provide Feedback")];
    let expected = |disable: bool| [&[on("Tab Group")][..], &own(disable), &[on("Close"), on("Close Tab Group")]].concat();
    assert_eq!(entries(&h), expected(false));
    h.key_press(egui::Key::Escape);
    h.run_steps(6);

    h.state_mut().run(COMMAND, json!({"enabled": true})).unwrap();
    h.run_steps(8);
    open_menu(&mut h);
    assert_eq!(entries(&h), expected(true));
}

#[test]
fn the_enable_button_works_from_the_keyboard() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    let focused = |h: &H| button(h).is_some_and(|button| button.accesskit_node().is_focused());
    // With the keyboard in the panel, Tab moves to the button.
    panel(&h).get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(2);
    let mut presses = 0;
    while !focused(&h) {
        presses += 1;
        assert!(presses < 8, "Tab reaches the button");
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }
    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    assert_eq!(flags(h.state()), [true]);
    // The state is text a screen reader gets, not an icon or a colour alone.
    assert!(says(&h, ON));
}

#[test]
fn no_sign_in_identity_or_cloud_rows() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&["doc"]);
    let mut shown = names(&h);
    h.state_mut().run(COMMAND, json!({"enabled": true})).unwrap();
    h.run_steps(8);
    shown.extend(names(&h));
    open_menu(&mut h);
    shown.extend(entries(&h).into_iter().map(|(label, _)| label));
    assert!(shown.iter().any(|name| name == ON) && shown.iter().any(|name| name == DISABLE), "{shown:?}");
    for word in ["Sign", "Account", "Identit", "Connect", "Publish", "Cloud"] {
        assert!(!shown.iter().any(|name| name.contains(word)), "{word}: {shown:?}");
    }
}
