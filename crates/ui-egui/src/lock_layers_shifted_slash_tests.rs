//! Ctrl+Shift+/ opens the Lock Layers dialog outside a type edit, while Ctrl+/ still locks at once (#28590). During a
//! type edit the key is Strikethrough: `input_tests::type_tool_format_keys_toggle_character_styles`.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::key;

const SHIFTED: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };

fn locks(app: &PhotocraftApp) -> photocraft_doc::Locks {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().locks
}

#[test]
fn shifted_slash_opens_the_dialog_only_where_the_menu_item_is_live() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // No document: the runtime declines the key itself, and the status names the menu item.
    key(&mut app, Key::Slash, SHIFTED);
    assert!(!app.dialog_open());
    assert!(app.ui.status_error && app.ui.status.contains("Lock Layers"), "{}", app.ui.status);

    // The Background, for which the Layer menu greys the item.
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    (app.ui.status, app.ui.status_error) = (String::new(), false);
    let background = locks(&app);
    key(&mut app, Key::Slash, SHIFTED);
    assert!(!app.dialog_open());
    assert!(app.ui.status_error && app.ui.status.contains("Lock Layers"), "{}", app.ui.status);
    assert_eq!(locks(&app), background);

    // On a US keyboard the press arrives as `?`.
    app.run("layer.new.layer", json!({})).unwrap();
    let before = locks(&app);
    key(&mut app, Key::Questionmark, SHIFTED);
    let dialog = app.framework.dialogs.open_dialogs().pop().expect("a dialog opened");
    assert!(crate::layers_panel_ui::owns(dialog.key.as_deref().unwrap_or_default()), "the Lock Layers dialog");
    assert_eq!(locks(&app), before, "nothing is locked until OK");
}
