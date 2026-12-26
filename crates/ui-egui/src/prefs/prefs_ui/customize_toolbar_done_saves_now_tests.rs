//! #25347: Done in the Customize Toolbar dialog writes the toolbar layout and the changed tool letters to the settings
//! file at once, not on the debounced store's next tick. Cancel writes nothing.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use craft::settings::{Location, OpenOptions, SettingsStore};
use photocraft_engine::Session;
use photocraft_engine::prefs::SavedPrefs;
use serde_json::{Value, json};

use super::CustomizeToolbarDialog;
use crate::{PhotocraftApp, Services};

fn launch(files: &Arc<MemoryFiles>) -> Box<PhotocraftApp> {
    let options = OpenOptions::new(Location::Dir("/memory/photocraft".into())).files(files.clone());
    PhotocraftApp::new(Session::new(), Services { settings: Some(SettingsStore::<SavedPrefs>::open_with(options)), ..Default::default() })
}

fn open(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, "edit.toolbar", json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap()
}

/// Clears the open dialog's Toolbar list and sets the Brush letter, as the user would before Done.
fn change(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let dialog = app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap();
    dialog.lists.clear_tools();
    dialog.set_letter(crate::state::Tool::Brush, "U").unwrap();
}

/// What a fresh launch on the same files reads: the stored toolbar and the Brush letter.
fn on_disk(files: &Arc<MemoryFiles>) -> [Value; 2] {
    let mut fresh = launch(files);
    let toolbar = fresh.run("prefs.get", json!({"path": "toolbar"})).unwrap();
    // A letter is stored only once it differs from the default, so an untouched Brush letter is absent (null).
    let shortcuts = fresh.run("prefs.get", json!({"path": "shortcuts"})).unwrap();
    [toolbar, shortcuts.get("tools.select.brush").cloned().unwrap_or(Value::Null)]
}

#[test]
fn done_writes_the_toolbar_and_letters_to_the_settings_file_at_once() {
    let files = Arc::new(MemoryFiles::default());
    let before = on_disk(&files);
    let mut app = launch(&files);
    let id = open(&mut app);
    change(&mut app, id);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let written = on_disk(&files);
    assert_ne!(written, before, "the file changed with no debounce wait");
    assert_eq!(written[0], app.run("prefs.get", json!({"path": "toolbar"})).unwrap());
    assert_eq!(written[1], json!("U"));
}

#[test]
fn cancel_writes_nothing() {
    let files = Arc::new(MemoryFiles::default());
    let before = on_disk(&files);
    let mut app = launch(&files);
    let id = open(&mut app);
    change(&mut app, id);
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(on_disk(&files), before);
}
