//! #28997: the Bitmap dialog keeps the chosen method when it is cancelled, and Output only at OK.
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::{Value, json};

use super::COMMAND;
use crate::PhotocraftApp;

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 4, "height": 4, "mode": "grayscale", "resolution": 72})).unwrap();
    app.sync_views();
}

fn passes(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let id = crate::filter_dialog::open(app, COMMAND).unwrap();
    passes(app);
    id
}

fn set(app: &mut PhotocraftApp, id: DialogId, name: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, name, value).unwrap();
}

fn shown(app: &PhotocraftApp, id: DialogId) -> (String, f64) {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    (fields.text("method").unwrap().to_owned(), fields.number("resolution").unwrap())
}

/// Halftone Screen… converts at the OK of its own dialog, which follows the Bitmap dialog's (#28996).
fn confirm_halftone_screen(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let second = app.framework.dialogs.stack().top().expect("the Halftone Screen dialog");
    crate::dialogs::confirm(app, &ctx, second).unwrap();
    passes(app);
}

#[test]
fn cancel_and_escape_keep_the_method_and_the_confirmed_output() {
    for escape in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        new_document(&mut app);
        let id = open(&mut app);
        set(&mut app, id, "method", json!("halftone"));
        set(&mut app, id, "resolution", json!(144));
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        passes(&mut app);
        confirm_halftone_screen(&mut app);

        new_document(&mut app);
        let history = app.session.active().unwrap().history.past_len();
        let id = open(&mut app);
        assert_eq!(shown(&app, id), ("halftone".to_owned(), 144.0), "OK is remembered");
        set(&mut app, id, "method", json!("pattern"));
        set(&mut app, id, "resolution", json!(150));
        let mut h = Harness::builder()
            .with_context(ctx)
            .with_size(egui::vec2(1200.0, 800.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        h.run_steps(3);
        if escape {
            h.key_press(egui::Key::Escape);
        } else {
            h.get_by_label("Cancel").click();
        }
        h.run_steps(4);
        assert!(h.state().framework.dialogs.get_dyn(id).is_none(), "escape {escape}");
        let current = h.state().session.active().unwrap();
        assert_eq!(current.doc.mode, photocraft_color::ColorMode::Grayscale);
        assert_eq!(current.history.past_len(), history);
        let id = open(h.state_mut());
        assert_eq!(shown(h.state(), id), ("pattern".to_owned(), 144.0), "escape {escape}");
    }
}

#[test]
fn cancelling_a_recorded_step_editor_keeps_the_menu_method() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    new_document(&mut app);
    let id = open(&mut app);
    set(&mut app, id, "method", json!("halftone"));
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app);
    confirm_halftone_screen(&mut app);

    new_document(&mut app);
    let id = crate::panels::actions::open_recorded_editor(&mut app, COMMAND, &json!({"method": "threshold"})).unwrap();
    passes(&mut app);
    assert_eq!(shown(&app, id).0, "threshold");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    passes(&mut app);

    let id = open(&mut app);
    assert_eq!(shown(&app, id).0, "halftone");
}
