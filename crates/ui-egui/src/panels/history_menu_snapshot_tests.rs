//! The History panel menu's New Snapshot entry opens its dialog at once, whatever Show New Snapshot
//! Dialog by Default says; the camera button's plain click keeps its own rule (`history::apply`).

use craft::ui::runtime::commands::CommandRef;
use serde_json::json;

use super::history_menu_ui::run_fired;
use crate::PhotocraftApp;

fn app_with_pref(dialog_by_default: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("history.options", json!({"showNewSnapshotDialogByDefault": dialog_by_default})).unwrap();
    app
}

/// Whether the newest open dialog is New Snapshot.
fn snapshot_dialog_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.open_dialogs().last().is_some_and(|d| d.key.as_deref().is_some_and(crate::snapshot_dialog::owns))
}

/// The menu's New Snapshot entry always asks for the name and source first, and takes no snapshot
/// until the dialog is confirmed, whether or not Show New Snapshot Dialog by Default is on.
#[test]
fn menu_new_snapshot_opens_dialog_even_with_plain_click_pref() {
    for dialog_by_default in [false, true] {
        let mut app = app_with_pref(dialog_by_default);
        let before = app.session.active().unwrap().snapshots().len();
        let app_ctx = app.ctx().clone();
        assert!(run_fired(&mut app, &app_ctx, &CommandRef::new("history.newSnapshot")), "New Snapshot is an item of the menu");
        assert!(snapshot_dialog_open(&app), "the menu entry opens the New Snapshot dialog (pref {dialog_by_default})");
        assert_eq!(
            app.session.active().unwrap().snapshots().len(),
            before,
            "no snapshot is taken before the dialog is confirmed (pref {dialog_by_default})"
        );
    }
}
