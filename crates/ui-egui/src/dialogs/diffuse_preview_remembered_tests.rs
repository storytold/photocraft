//! #29475: Diffuse's Preview box is kept after OK and not after Cancel.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "filter.stylize.diffuse";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 8, "height": 8})).expect("a document");
    app.sync_views();
    app
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).expect("the command opens its dialog");
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("a parameter dialog is open");
    assert_eq!(dialog.key(), Some(COMMAND), "the open form is Diffuse");
    dialog.id()
}

fn previewing(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").is_previewing()
}

fn set_preview(app: &mut PhotocraftApp, id: DialogId, on: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "preview", Value::Bool(on)).expect("the Preview box");
}

fn close(app: &mut PhotocraftApp, id: DialogId, confirm: bool) {
    let ctx = app.ctx().clone();
    if confirm {
        crate::dialogs::confirm(app, &ctx, id).expect("OK");
    } else {
        crate::dialogs::cancel(app, &ctx, id).expect("Cancel");
    }
    crate::dialogs::testing::show(app);
    assert!(app.framework.dialogs.get_dyn(id).is_none(), "the dialog closed");
}

#[test]
fn diffuse_preview_box_is_kept_after_ok_and_not_after_cancel() {
    let mut app = app();

    let id = open(&mut app);
    assert!(previewing(&app, id), "on with nothing remembered");
    set_preview(&mut app, id, false);
    close(&mut app, id, true);

    let id = open(&mut app);
    assert!(!previewing(&app, id), "off after OK with it off");
    set_preview(&mut app, id, true);
    close(&mut app, id, false);

    // A run without the dialog leaves the box alone.
    app.run(COMMAND, json!({"seed": 3})).expect("Diffuse runs");

    let id = open(&mut app);
    assert!(!previewing(&app, id), "Cancel stores nothing");
    set_preview(&mut app, id, true);
    close(&mut app, id, true);

    let id = open(&mut app);
    assert!(previewing(&app, id), "on after OK with it on");
}

#[test]
fn editing_a_diffuse_smart_filter_leaves_the_remembered_box_alone() {
    let mut app = app();
    let id = open(&mut app);
    set_preview(&mut app, id, false);
    close(&mut app, id, true);

    let id = crate::filter_dialog::open_smart_edit(&mut app, COMMAND, &Map::new(), Value::Null).expect("the smart filter's form");
    crate::dialogs::testing::show(&mut app);
    assert!(previewing(&app, id), "the smart filter's form does not use the box");
    close(&mut app, id, false);

    let id = open(&mut app);
    assert!(!previewing(&app, id), "the smart filter's form does not change the box");
}
