//! View › Guides › Lock Guides belongs to each document, as Snap and View › Show do (#30845).

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::canvas_tool_menu::{self, CanvasToolMenu, MenuKind};
use crate::state::Tool;

const LOCK: &str = "view.lockGuides";

fn app_without_document() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// A new 200 × 100 document, active, with a vertical guide at 100 and the Move tool.
fn new_doc(app: &mut PhotocraftApp) -> usize {
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 100})).unwrap();
    app.session.active_index().unwrap()
}

fn activate(app: &mut PhotocraftApp, index: usize) {
    app.session.set_active(index);
    app.sync_views();
}

fn toggle(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, LOCK, json!({})).unwrap();
}

/// The View › Guides › Lock Guides check.
fn menu_checked(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, LOCK).and_then(|row| row.kind.checked()).unwrap()
}

fn guide_x(app: &PhotocraftApp) -> Vec<f64> {
    app.session.active().unwrap().doc.guides.vertical.clone()
}

/// Drags across the active document's guide from x 100 to x 140 with the Move tool.
fn drag_guide(app: &mut PhotocraftApp) {
    testing::press(app, [100.0, 50.0], Modifiers::NONE);
    testing::move_to(app, [120.0, 50.0], Modifiers::NONE);
    testing::move_to(app, [140.0, 50.0], Modifiers::NONE);
    testing::release(app, [140.0, 50.0], Modifiers::NONE);
}

/// The guide's right-click menu, opened on the active document's unlocked guide and closed again.
fn guide_menu(app: &mut PhotocraftApp) -> CanvasToolMenu {
    testing::secondary_click(app, [100.0, 50.0], Modifiers::NONE);
    let menu = app.ui.canvas_tool_menu.take().unwrap();
    assert_eq!(menu.kind, MenuKind::Guide);
    menu
}

/// What the readers of the lock say for the active document: the View menu check, that guides take no clicks, and
/// the check in the guide's right-click menu opened on it.
fn readers(app: &PhotocraftApp, menu: &CanvasToolMenu) -> [bool; 3] {
    let menu = CanvasToolMenu { doc: app.session.active().map(|st| st.doc.id), ..menu.clone() };
    [menu_checked(app), !crate::guide_select::interactive(app), canvas_tool_menu::mode_checked(app, &menu, LOCK)]
}

#[test]
fn locking_one_document_leaves_a_new_document_unlocked() {
    let mut app = app_without_document();
    new_doc(&mut app);
    let menu = guide_menu(&mut app);
    toggle(&mut app);
    assert_eq!(readers(&app, &menu), [true; 3], "A is locked");
    new_doc(&mut app);
    assert_eq!(readers(&app, &menu), [false; 3], "B starts unlocked");
    drag_guide(&mut app);
    assert_eq!(guide_x(&app), vec![140.0], "B's guide moves");
}

#[test]
fn switching_back_shows_the_first_document_locked_again() {
    let mut app = app_without_document();
    let a = new_doc(&mut app);
    let menu = guide_menu(&mut app);
    toggle(&mut app);
    let b = new_doc(&mut app);
    activate(&mut app, a);
    assert_eq!(readers(&app, &menu), [true; 3], "A is still locked");
    drag_guide(&mut app);
    assert_eq!(guide_x(&app), vec![100.0], "A's guide stays put");
    activate(&mut app, b);
    assert_eq!(readers(&app, &menu), [false; 3], "B is still unlocked");
    toggle(&mut app);
    activate(&mut app, a);
    toggle(&mut app);
    assert_eq!(readers(&app, &menu), [false; 3], "unlocking A");
    activate(&mut app, b);
    assert_eq!(readers(&app, &menu), [true; 3], "keeps B locked");
}

#[test]
fn the_shortcut_and_the_guides_right_click_menu_lock_the_current_document_only() {
    let mut app = app_without_document();
    let a = new_doc(&mut app);
    let b = new_doc(&mut app);
    testing::key(&mut app, Key::Semicolon, Modifiers::COMMAND | Modifiers::ALT);
    assert!(menu_checked(&app), "the shortcut locks B");
    activate(&mut app, a);
    assert!(!menu_checked(&app), "but not A");
    testing::secondary_click(&mut app, [100.0, 50.0], Modifiers::NONE);
    assert_eq!(app.ui.canvas_tool_menu.as_ref().map(|menu| &menu.kind), Some(&MenuKind::Guide));
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, LOCK);
    assert!(menu_checked(&app), "the guide's menu locks A");
    activate(&mut app, b);
    testing::key(&mut app, Key::Semicolon, Modifiers::COMMAND | Modifiers::ALT);
    assert!(!menu_checked(&app), "the shortcut unlocks B");
    activate(&mut app, a);
    assert!(menu_checked(&app), "and leaves A locked");
}

#[test]
fn locking_adds_no_history_step_and_leaves_the_document_alone() {
    let mut app = app_without_document();
    let a = new_doc(&mut app);
    new_doc(&mut app);
    for index in [a, a, 1, 1] {
        activate(&mut app, index);
        let before = app.session.active().unwrap();
        let (revision, steps, doc) = (before.revision, before.history.past_len(), before.doc.clone());
        toggle(&mut app);
        let after = app.session.active().unwrap();
        assert_eq!(after.history.past_len(), steps, "no history step");
        assert_eq!(after.revision, revision, "the document doesn't change, so the lock isn't saved with it");
        assert!(std::sync::Arc::ptr_eq(&after.doc, &doc));
    }
}

/// Edit Selected Guides keeps its draft while its document's lock stays as it was: another document's lock doesn't
/// make it stale.
#[test]
fn another_documents_lock_leaves_edit_selected_guides_open() {
    let mut app = app_without_document();
    let a = new_doc(&mut app);
    let b = new_doc(&mut app);
    activate(&mut app, a);
    testing::click(&mut app, [100.0, 50.0], Modifiers::NONE);
    assert_eq!(crate::guide_select::selected(&app), Some((true, 0)));
    crate::new_guide_ui::open_edit(&mut app).unwrap();
    assert!(crate::guide_edit::retryable(&app));
    activate(&mut app, b);
    toggle(&mut app);
    activate(&mut app, a);
    assert!(crate::guide_edit::retryable(&app), "A's lock didn't change");
    toggle(&mut app);
    assert!(!crate::guide_edit::retryable(&app), "locking A does");
}

/// Not measured in the reference: a lock set with no document open. As today, it is checked in the menu and the
/// next document opens with it.
#[test]
fn a_lock_set_with_no_document_open_carries_into_the_next_document() {
    let mut app = app_without_document();
    toggle(&mut app);
    assert!(menu_checked(&app));
    new_doc(&mut app);
    assert!(menu_checked(&app), "the new document opens locked");
    assert!(!crate::guide_select::interactive(&app));
    toggle(&mut app);
    assert!(!menu_checked(&app));
    assert!(crate::guide_select::interactive(&app));
}

fn bare_document(name: &str) -> photocraft_doc::Document {
    photocraft_doc::Document::new(name, photocraft_geom::Size::new(200, 100), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8)
}

/// The menu check of each open document, in tab order.
fn checks(app: &mut PhotocraftApp) -> Vec<bool> {
    (0..app.session.documents().len())
        .map(|index| {
            activate(app, index);
            menu_checked(app)
        })
        .collect()
}

/// A script that closes the last document and opens another before the UI syncs: the same as a Close and a New, which
/// keep the lock shown with no document open.
#[test]
fn closing_the_last_document_and_opening_another_between_syncs_keeps_the_lock() {
    let mut app = app_without_document();
    new_doc(&mut app);
    toggle(&mut app);
    drop(app.session.close(0));
    app.session.add_document(bare_document("replacement"), None);
    app.sync_views();
    assert_eq!(checks(&mut app), [true], "the replacement opens locked");
}

/// A locked document closed and reopened under its saved ID, with another still open, is a new opening: unlocked.
#[test]
fn a_document_reopened_under_a_closed_ones_id_starts_unlocked() {
    let mut app = app_without_document();
    let a = new_doc(&mut app);
    toggle(&mut app);
    new_doc(&mut app);
    activate(&mut app, a);
    let saved = (*app.session.active().unwrap().doc).clone();
    drop(app.session.close(a));
    app.session.add_document(saved.clone(), None);
    assert_eq!(app.session.active().unwrap().doc.id, saved.id, "the reopened document keeps the saved ID");
    app.sync_views();
    assert_eq!(checks(&mut app), [false, false], "neither the reopened document nor the other one is locked");
    toggle(&mut app);
    assert!(menu_checked(&app), "the reopened document can be locked");
}

/// Files opened in one batch with no document open: the first takes the lock shown then, those opened beside it
/// start unlocked.
#[test]
fn only_the_first_of_a_batch_opened_with_no_document_takes_the_lock() {
    let mut app = app_without_document();
    toggle(&mut app);
    for name in ["first", "second", "third"] {
        app.session.add_document(bare_document(name), None);
    }
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let before_sync: Vec<_> = ids.iter().map(|&id| app.document_guide_lock(Some(id))).collect();
    assert_eq!(before_sync, [true, false, false], "the lookup before the sync says what the sync will give");
    app.sync_views();
    assert_eq!(checks(&mut app), [true, false, false]);
}

/// The new document opens before the last old one closes, so the session is never empty and it starts unlocked, though
/// the final document list is the same as for a close and a new.
#[test]
fn opening_a_document_before_closing_the_last_old_one_starts_it_unlocked() {
    let mut app = app_without_document();
    new_doc(&mut app);
    toggle(&mut app);
    app.session.add_document(bare_document("replacement"), None);
    drop(app.session.close(0));
    app.sync_views();
    assert_eq!(checks(&mut app), [false], "the replacement opens unlocked");
}

/// Lock Guides invoked before the UI syncs a replacement opened after the last locked document closed: the replacement
/// shows the lock it will start with, so the toggle unlocks it.
#[test]
fn locking_before_the_sync_toggles_a_replacement_opened_after_the_last_close() {
    let mut app = app_without_document();
    new_doc(&mut app);
    toggle(&mut app);
    drop(app.session.close(0));
    app.session.add_document(bare_document("replacement"), None);
    toggle(&mut app);
    assert_eq!(checks(&mut app), [false], "the first toggle unlocks it");
    toggle(&mut app);
    assert_eq!(checks(&mut app), [true]);
}

/// An unfinished Edit Selected Guides draft belongs to the opening it began on: a document reopened under the same ID
/// with the same revision, guide and lock is a successor, not the same document.
#[test]
fn an_edit_selected_guides_draft_does_not_apply_to_a_reopened_document() {
    let mut app = app_without_document();
    // Opened as it is, with its guide: no command has moved its revision.
    let mut first = bare_document("first");
    first.guides.vertical.push(100.0);
    let a = app.session.add_document(first, None);
    app.sync_views();
    new_doc(&mut app);
    activate(&mut app, a);
    testing::click(&mut app, [100.0, 50.0], Modifiers::NONE);
    crate::new_guide_ui::open_edit(&mut app).unwrap();
    activate(&mut app, 1);
    toggle(&mut app);
    activate(&mut app, a);
    let saved = (*app.session.active().unwrap().doc).clone();
    let revision = app.session.active().unwrap().revision;
    drop(app.session.close(a));
    app.session.add_document(saved, None);
    app.sync_views();
    assert_eq!(app.session.active().unwrap().revision, revision, "the successor matches the draft's document in everything but its opening");
    assert!(!crate::guide_edit::retryable(&app));
}

/// Not measured in the reference: whether the lock lasts past a restart. As today, the remembered View items leave
/// it out.
#[test]
fn the_lock_is_not_remembered_across_restarts() {
    let mut app = app_without_document();
    new_doc(&mut app);
    toggle(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::view_cmds::persist(&mut app, &ctx);
    let saved = app.session.prefs().view_extras.to_string();
    assert!(!saved.to_lowercase().contains("lock"), "{saved}");
}
