//! A filter dialog's refusal notice is in the interface language, like its status line (#34403 review).

use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

#[test]
fn an_empty_layer_refusal_from_the_filter_dialog_stays_translated() {
    const FRENCH: &str = "Flou de surface impossible : la zone est vide.";
    const CATALOG: &str = "\tCould not complete the Surface Blur command because the selected area is empty.\tFlou de surface impossible : la zone est vide.\n";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 24, "height": 20, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();

    let previous = crate::i18n::current();
    crate::i18n::set_current(crate::i18n::fixture_lang("fr", CATALOG));
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, "filter.blur.surfaceBlur", Value::Null).unwrap();
    let id = reply["dialog"].as_str().unwrap();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|dialog| dialog.id).find(|dialog| dialog.value().to_string() == id).unwrap();
    crate::dialogs::testing::show(&mut app);
    let _ = crate::dialogs::testing::confirm(&mut app, dialog);
    crate::i18n::set_current(previous);

    assert_eq!(app.ui.status, FRENCH);
    assert!(app.ui.status_error);
}
