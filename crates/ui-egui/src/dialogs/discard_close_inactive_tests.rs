//! Closing a modified background tab shows that document before asking about it (#27772).

use craft::ui::dialog::DialogId;
use photocraft_doc::DocId;
use photocraft_engine::jobs::JobId;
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
    close_first(dirty, |_| {})
}

/// [`close_background_tab`], with `arrange` run right before the close.
fn close_first(dirty: bool, arrange: impl FnOnce(&mut PhotocraftApp)) -> (Prompted, DocId, DocId) {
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
    arrange(&mut app);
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
    // A third document in front: closing the first alone would make its neighbour, the second, active.
    let mut previous = None;
    let (mut h, _, _) = close_first(true, |app| {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.sync_views();
        previous = app.session.active().map(|d| d.doc.id);
    });
    answer(&mut h, "dontSave");
    assert_eq!(h.state().session.documents().len(), 2);
    assert_eq!(active(&h), previous);
}

#[test]
fn an_unmodified_background_tab_closes_without_changing_the_active_one() {
    let (h, _, second) = close_background_tab(false);
    assert!(h.state().discard.is_none());
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(active(&h), Some(second));
}

/// Puts the first document in a floating window.
fn float_first(app: &mut PhotocraftApp) {
    let key = crate::state::ViewKey::first(app.session.documents()[0].doc.id);
    let mut group = craft::behavior::dock::DocumentGroup::new(7, vec![key]);
    group.shown = Some(key);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
    app.ui.document_windows.floating.push((group, rect));
}

/// The card of a file still opening covers the document in the canvas, so it must not stay in front.
#[test]
fn the_document_asked_about_is_shown_over_an_opening_files_card() {
    let (h, first, _) = close_first(true, |app| app.jobs.focus = Some(JobId(42)));
    assert_eq!(active(&h), Some(first));
    assert_eq!(h.state().jobs.focus, None);
}

#[test]
fn closing_a_floating_document_keeps_what_the_main_window_shows() {
    for first_active in [false, true] {
        let (mut h, first, second) = close_first(true, |app| {
            float_first(app);
            app.session.set_active(usize::from(!first_active));
            app.jobs.focus = Some(JobId(42));
        });
        assert_eq!(active(&h), Some(if first_active { first } else { second }));
        assert_eq!(h.state().jobs.focus, Some(JobId(42)), "the question leaves the card, first_active={first_active}");
        answer(&mut h, "dontSave");
        assert_eq!(active(&h), Some(second));
        assert_eq!(h.state().jobs.focus, Some(JobId(42)), "the answer leaves the card, first_active={first_active}");
    }
}
