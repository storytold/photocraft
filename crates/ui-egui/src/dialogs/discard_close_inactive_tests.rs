//! Closing a modified background tab shows that document before asking about it (#27772).

use craft::ui::dialog::DialogId;
use photocraft_doc::DocId;
use serde_json::json;

use crate::PhotocraftApp;

type Prompted = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn active(h: &Prompted) -> Option<DocId> {
    h.state().session.active().map(|d| d.doc.id)
}

fn question(h: &Prompted) -> DialogId {
    crate::discard_ui::host_id(h.state()).expect("the question is open")
}

/// Two documents with the second active, and a close of the first (modified if `dirty`).
fn close_background_tab(dirty: bool) -> (Prompted, DocId, DocId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..2 {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    }
    app.sync_views();
    if dirty {
        app.session.set_active(0);
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.set_active(1);
    }
    let first = app.session.documents()[0].doc.id;
    let second = app.session.documents()[1].doc.id;
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx.clone())
        .with_size(egui::vec2(800.0, 600.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({"document": 0})).unwrap();
    h.run_steps(3);
    (h, first, second)
}

fn answer(h: &mut Prompted, choice: &str) {
    let (ctx, id) = (h.ctx.clone(), question(h));
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("the question takes the answer");
    h.run_steps(2);
}

#[test]
fn the_document_asked_about_is_shown_and_stays_after_cancel() {
    let (mut h, first, _) = close_background_tab(true);
    assert_eq!(active(&h), Some(first));
    answer(&mut h, "cancel");
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().len(), 2);
    assert_eq!(active(&h), Some(first));
}

#[test]
fn dont_save_gives_the_previous_document_back() {
    let (mut h, _, second) = close_background_tab(true);
    answer(&mut h, "dontSave");
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(active(&h), Some(second));
}

#[test]
fn an_unmodified_background_tab_closes_without_changing_the_active_one() {
    let (h, _, second) = close_background_tab(false);
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(active(&h), Some(second));
}
