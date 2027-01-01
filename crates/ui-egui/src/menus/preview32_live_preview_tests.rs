//! #27387: 32-bit Preview Options has a Preview check box, on when it opens, and the canvas shows the dialog's values
//! while it is on. Nothing is written before OK, so Cancel, Escape and Preview off show the document's own values.
//! With #27407 the values are the document's: the dialog opens on them, also after Undo.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::HdrPreview;
use serde_json::{Value, json};

use super::PREVIEW32;
use crate::{PhotocraftApp, Services};

type App = Harness<'static, Box<PhotocraftApp>>;

/// An app whose active document is a new 32-bit one.
fn app() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    new_doc(&mut app);
    let ctx = app.ctx().clone();
    (app, ctx)
}

fn new_doc(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 16, "height": 16, "depth": 32})).unwrap();
}

/// Opens the dialog from the menu on the active document.
fn open(app: &mut PhotocraftApp, ctx: &egui::Context) -> DialogId {
    crate::menus::invoke(app, ctx, PREVIEW32, json!({})).unwrap();
    app.framework.dialogs.open_dialogs().last().expect("the dialog is open").id
}

fn set(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId, field: &str, value: Value) {
    app.framework.dialogs.set_json_field(ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

/// What the canvas shader gets for the active document: (exposure, gamma), `None` for the plain display.
fn canvas(app: &PhotocraftApp) -> Option<[f32; 2]> {
    canvas_of(app, app.session.active_index().unwrap())
}

fn canvas_of(app: &PhotocraftApp, index: usize) -> Option<[f32; 2]> {
    super::preview32_shown(app, &app.session.documents()[index].doc).map(|h| [h.exposure, h.gamma])
}

/// The values the active document holds.
fn stored(app: &PhotocraftApp) -> HdrPreview {
    stored_of(app, app.session.active_index().unwrap())
}

fn stored_of(app: &PhotocraftApp, index: usize) -> HdrPreview {
    app.session.documents()[index].doc.hdr_preview
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn previewing(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog").is_previewing()
}

/// The dialog's Exposure and Gamma fields.
fn fields(app: &PhotocraftApp, id: DialogId) -> (Option<f64>, Option<f64>) {
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog").fields();
    (fields.number("exposure"), fields.number("gamma"))
}

fn is_open(app: &PhotocraftApp) -> bool {
    !app.framework.dialogs.open_dialogs().is_empty()
}

/// The dialogs of `app`, drawn in a window.
fn harness(app: Box<PhotocraftApp>) -> App {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn preview_box(h: &App) -> Option<Toggled> {
    h.query_all_by_role(Role::CheckBox)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Preview")))
        .expect("a Preview check box")
        .accesskit_node()
        .toggled()
}

#[test]
fn the_dialog_opens_with_preview_on() {
    let (mut app, ctx) = app();
    let id = open(&mut app, &ctx);
    assert!(previewing(&app, id));
    let h = harness(app);
    assert_eq!(preview_box(&h), Some(Toggled::True));
    // Every opening starts with it on, also after one that ended with it off.
    let mut app = h.into_state();
    set(&mut app, &ctx, id, "preview", json!(false));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    let id = open(&mut app, &ctx);
    assert!(previewing(&app, id));
}

#[test]
fn preview_toggles_by_keyboard() {
    let (mut app, ctx) = app();
    let id = open(&mut app, &ctx);
    set(&mut app, &ctx, id, "exposure", json!(-3));
    let mut h = harness(app);
    // Tab reaches the box from wherever the focus starts.
    let focused = |h: &App| {
        h.query_all_by_role(Role::CheckBox).any(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with("Preview")) && node.is_focused())
    };
    for _ in 0..12 {
        if focused(&h) {
            break;
        }
        h.key_press(Key::Tab);
        h.run_steps(2);
    }
    assert!(focused(&h), "Tab reaches the Preview box");
    h.key_press(Key::Space);
    h.run_steps(3);
    assert!(!previewing(h.state(), id), "Space switches Preview off");
    assert_eq!(preview_box(&h), Some(Toggled::False));
    assert_eq!(canvas(h.state()), None, "the canvas shows the document's own values");
    h.key_press(Key::Space);
    h.run_steps(3);
    assert!(previewing(h.state(), id));
    assert_eq!(canvas(h.state()), Some([-3.0, 1.0]));
}

#[test]
fn a_field_change_shows_on_the_canvas_before_ok() {
    let (mut app, ctx) = app();
    let id = open(&mut app, &ctx);
    assert_eq!(canvas(&app), None);
    let mut version = crate::panels::region_versions::canvas(&app);
    for (field, value, want) in [("exposure", json!(-3), [-3.0, 1.0]), ("gamma", json!(2), [-3.0, 2.0]), ("exposure", json!(1.5), [1.5, 2.0])] {
        set(&mut app, &ctx, id, field, value);
        assert_eq!(canvas(&app), Some(want), "{field}");
        // No pointer moved: the canvas redraws because its version changed.
        let now = crate::panels::region_versions::canvas(&app);
        assert_ne!(now, version, "{field}: the canvas is drawn again");
        version = now;
    }
    assert_eq!(stored(&app), HdrPreview::default(), "nothing reaches the document before OK");
    assert_eq!(steps(&app), 0);
}

#[test]
fn highlight_compression_shows_the_plain_display() {
    let (mut app, ctx) = app();
    app.run(PREVIEW32, json!({"exposure": 2})).unwrap();
    let id = open(&mut app, &ctx);
    assert_eq!(canvas(&app), Some([2.0, 1.0]));
    let version = crate::panels::region_versions::canvas(&app);
    set(&mut app, &ctx, id, "method", json!("highlightCompression"));
    assert_eq!(canvas(&app), None, "the method does nothing on the canvas yet (#27384)");
    assert_ne!(crate::panels::region_versions::canvas(&app), version);
    set(&mut app, &ctx, id, "method", json!("exposureGamma"));
    assert_eq!(canvas(&app), Some([2.0, 1.0]));
}

#[test]
fn preview_off_shows_the_opening_values() {
    let (mut app, ctx) = app();
    app.run(PREVIEW32, json!({"exposure": 2})).unwrap();
    let id = open(&mut app, &ctx);
    set(&mut app, &ctx, id, "exposure", json!(-3));
    assert_eq!(canvas(&app), Some([-3.0, 1.0]));
    let version = crate::panels::region_versions::canvas(&app);
    set(&mut app, &ctx, id, "preview", json!(false));
    assert_eq!(canvas(&app), Some([2.0, 1.0]), "the display from when the dialog opened, which was not the default");
    assert_ne!(crate::panels::region_versions::canvas(&app), version, "the canvas is drawn again");
    assert_eq!(fields(&app, id), (Some(-3.0), Some(1.0)), "the dialog keeps its values");
    set(&mut app, &ctx, id, "preview", json!(true));
    assert_eq!(canvas(&app), Some([-3.0, 1.0]));
}

#[test]
fn cancel_and_escape_add_no_step_and_restore_the_display() {
    let (mut app, ctx) = app();
    app.run(PREVIEW32, json!({"exposure": 2})).unwrap();
    let before = (steps(&app), stored(&app));

    let id = open(&mut app, &ctx);
    set(&mut app, &ctx, id, "exposure", json!(-3));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert!(!is_open(&app));
    assert_eq!(canvas(&app), Some([2.0, 1.0]), "Cancel");
    assert_eq!((steps(&app), stored(&app)), before, "Cancel");

    let id = open(&mut app, &ctx);
    set(&mut app, &ctx, id, "gamma", json!(3));
    let mut h = harness(app);
    assert_eq!(canvas(h.state()), Some([2.0, 3.0]));
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!is_open(h.state()), "Escape closes the dialog");
    assert_eq!(canvas(h.state()), Some([2.0, 1.0]), "Escape");
    assert_eq!((steps(h.state()), stored(h.state())), before, "Escape");
}

#[test]
fn reset_shows_the_opening_values() {
    let (mut app, ctx) = app();
    app.run(PREVIEW32, json!({"exposure": 2, "gamma": 1.5})).unwrap();
    let id = open(&mut app, &ctx);
    set(&mut app, &ctx, id, "exposure", json!(-3));
    set(&mut app, &ctx, id, "gamma", json!(4));
    let mut h = harness(app);
    // Holding Alt turns Cancel into Reset.
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let reset = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(Event::PointerMoved(reset));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: reset, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
    }
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(is_open(h.state()), "Reset keeps the dialog open");
    assert_eq!(fields(h.state(), id), (Some(2.0), Some(1.5)));
    assert_eq!(canvas(h.state()), Some([2.0, 1.5]));
    assert_eq!(steps(h.state()), 1, "Reset adds no step");
}

#[test]
fn ok_applies_with_preview_on_or_off_on_its_document_only() {
    let (mut app, ctx) = app();
    app.run(PREVIEW32, json!({"exposure": 1})).unwrap();
    let other = app.session.active_index().unwrap();
    new_doc(&mut app);
    let pixels = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        photocraft_compose::render(doc, doc.bounds()).px.clone()
    };
    let shown = pixels(&app);
    for (round, preview, exposure) in [(1, true, -3.0), (2, false, 4.0)] {
        let id = open(&mut app, &ctx);
        set(&mut app, &ctx, id, "exposure", json!(exposure));
        set(&mut app, &ctx, id, "preview", json!(preview));
        assert_eq!(canvas_of(&app, other), Some([1.0, 1.0]), "the open dialog shows on its own document only");
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        assert!(!is_open(&app));
        assert_eq!(stored(&app), HdrPreview { highlight_compression: false, exposure: exposure as f32, gamma: 1.0 }, "Preview {preview}");
        assert_eq!(canvas(&app), Some([exposure as f32, 1.0]));
        assert_eq!(steps(&app), round, "OK adds one step");
        assert_eq!(app.session.active().unwrap().history.undo_label(), Some("32-Bit Preview Options"));
    }
    assert_eq!(pixels(&app), shown, "the pixels are unchanged");
    assert_eq!(canvas_of(&app, other), Some([1.0, 1.0]));
    assert_eq!(stored_of(&app, other).exposure, 1.0);
}

#[test]
fn the_dialog_opens_on_the_active_documents_values() {
    let (mut app, ctx) = app();
    let id = open(&mut app, &ctx);
    // Drawn, so anything the dialog remembers between openings is read and written.
    let mut h = harness(app);
    set(h.state_mut(), &ctx, id, "exposure", json!(2));
    set(h.state_mut(), &ctx, id, "gamma", json!(1.5));
    h.run_steps(2);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(2);
    assert_eq!(stored(h.state()).exposure, 2.0);
    // A second document has its own values, not the ones the dialog had last.
    new_doc(h.state_mut());
    let id = open(h.state_mut(), &ctx);
    h.run_steps(4);
    assert_eq!(fields(h.state(), id), (Some(0.0), Some(1.0)));
    assert_eq!(canvas(h.state()), None);
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
}

/// #27407: after Undo the reopened dialog and the canvas show the values from before the step, after Redo the new ones.
#[test]
fn the_reopened_dialog_shows_the_undone_values() {
    let (mut app, ctx) = app();
    for (exposure, gamma) in [(1.0, 1.0), (2.0, 1.5)] {
        let id = open(&mut app, &ctx);
        set(&mut app, &ctx, id, "exposure", json!(exposure));
        set(&mut app, &ctx, id, "gamma", json!(gamma));
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    }
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(canvas(&app), Some([1.0, 1.0]));
    let id = open(&mut app, &ctx);
    assert_eq!(fields(&app, id), (Some(1.0), Some(1.0)));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(canvas(&app), Some([2.0, 1.5]));
    let id = open(&mut app, &ctx);
    assert_eq!(fields(&app, id), (Some(2.0), Some(1.5)));
}

/// OK after the active document changed under the open dialog gives the values to neither document.
#[test]
fn ok_on_another_document_is_refused() {
    let (mut app, ctx) = app();
    let first = app.session.active_index().unwrap();
    let id = open(&mut app, &ctx);
    set(&mut app, &ctx, id, "exposure", json!(3));
    new_doc(&mut app);
    assert_eq!(canvas(&app), None, "the other document's canvas does not preview");
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(stored(&app), HdrPreview::default());
    assert_eq!(stored_of(&app, first), HdrPreview::default());
    assert!(app.ui.status_error, "{}", app.ui.status);
}
