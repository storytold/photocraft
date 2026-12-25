//! #14674: the Global Light dialog has a Preview box, on the first time. With it on, the canvas preview runs the
//! command on the preview copy, so effects that use Global Light follow the typed angle while effects with their own
//! angle stay. Preview off shows the document as it is, OK applies the typed values as one "Global Light" step, and
//! Cancel and Escape leave the document and its history alone. The box keeps its last state for the next opening in
//! this app run, as Scale Effects' does, each dialog its own.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_compose::Buffer;
use serde_json::{Value, json};

use super::{GLOBAL_LIGHT, SCALE_EFFECTS, open, preview_document, preview_factor};
use crate::{PhotocraftApp, Services};

/// A 64 x 64 white document with two red squares on their own layers, each with a hard Drop Shadow: the left one
/// (x 4..20) uses Global Light, the right one (x 40..56) has its own 120° angle.
fn app_with_shadows() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    for (x, global) in [(4, true), (40, false)] {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": x, "y": 24, "width": 16, "height": 16})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("layer.layerStyle.dropShadow", json!({"distance": 6, "size": 0, "opacity": 100, "angle": 120, "useGlobalLight": global})).unwrap();
    }
    app
}

fn dialog(app: &PhotocraftApp, id: DialogId) -> &HostedParamDialog {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open")
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
}

fn passes(app: &mut PhotocraftApp, n: usize) {
    let ctx = app.ctx().clone();
    for _ in 0..n {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn light(app: &PhotocraftApp) -> (f64, f64) {
    let light = app.session.active().unwrap().doc.global_light;
    (f64::from(light.angle), f64::from(light.altitude))
}

/// The live canvas preview of the open dialog, when it shows one.
fn live_preview(app: &mut PhotocraftApp) -> Option<std::sync::Arc<photocraft_doc::Document>> {
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(app, 0, &ctx);
    app.filter_preview.as_ref().and_then(|p| p.result.clone())
}

/// The pixels of `buffer` in the columns `xs`.
fn columns(buffer: &Buffer, xs: std::ops::Range<usize>) -> Vec<[f32; 4]> {
    let w = buffer.rect.width() as usize;
    buffer.px.chunks(w.max(1)).flat_map(|row| row.get(xs.clone()).unwrap_or_default().to_vec()).collect()
}

#[test]
fn the_dialog_shows_a_preview_box_on_the_first_time() {
    let mut app = app_with_shadows();
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    passes(&mut app, 2);
    assert!(dialog(&app, id).is_previewing(), "Preview is on the first time");
}

#[test]
fn the_preview_moves_only_the_effects_that_use_global_light() {
    let app = app_with_shadows();
    let st = app.session.active().unwrap();
    let (doc, active) = (&st.doc, st.active_layer);
    let at = |angle: f64| photocraft_compose::flatten(&preview_document(doc, active, GLOBAL_LIGHT, &json!({"angle": angle, "altitude": 30}), 1).unwrap());
    let (opening, turned) = (at(120.0), at(0.0));
    assert_ne!(columns(&opening, 0..32), columns(&turned, 0..32), "the Global Light shadow follows the new angle");
    assert_eq!(columns(&opening, 32..64), columns(&turned, 32..64), "the shadow with its own angle stays");
}

#[test]
fn preview_on_shows_the_typed_light_and_edits_nothing() {
    let mut app = app_with_shadows();
    let (revision, steps) = (app.session.active().unwrap().revision, history(&app));
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "angle", json!(0.0));
    set(&mut app, id, "altitude", json!(45.0));
    passes(&mut app, 2);
    let shown = live_preview(&mut app).expect("the live preview ran");
    assert_eq!((f64::from(shown.global_light.angle), f64::from(shown.global_light.altitude)), (0.0, 45.0));
    assert_eq!(app.session.active().unwrap().revision, revision, "the preview edits nothing");
    assert_eq!(history(&app), steps);
}

#[test]
fn preview_off_shows_the_document_and_ok_applies_the_typed_values_as_one_step() {
    let mut app = app_with_shadows();
    let steps = history(&app);
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "preview", json!(false));
    set(&mut app, id, "angle", json!(60.0));
    set(&mut app, id, "altitude", json!(45.0));
    passes(&mut app, 2);
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(&mut app, 0, &ctx);
    assert!(app.filter_preview.as_ref().and_then(|p| p.result.as_ref()).is_none(), "Preview off shows the document");
    assert_eq!(light(&app), (120.0, 30.0));

    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app, 3);
    assert_eq!(light(&app), (60.0, 45.0));
    assert_eq!(history(&app), steps + 1, "one history state");
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Global Light"));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(light(&app), (120.0, 30.0), "undo restores the old light");
}

#[test]
fn cancel_and_escape_leave_the_document_and_history_alone() {
    let mut app = app_with_shadows();
    let (revision, steps) = (app.session.active().unwrap().revision, history(&app));
    let ctx = app.ctx().clone();

    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "angle", json!(0.0));
    passes(&mut app, 2);
    assert!(live_preview(&mut app).is_some(), "the preview ran before Cancel");
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    passes(&mut app, 2);
    assert_eq!(light(&app), (120.0, 30.0));
    assert_eq!((app.session.active().unwrap().revision, history(&app)), (revision, steps));

    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "angle", json!(0.0));
    passes(&mut app, 2);
    let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    crate::testing::run_ui(&ctx, egui::RawInput { events: vec![escape], ..Default::default() }, |ui| crate::dialogs::run(&mut app, ui));
    passes(&mut app, 3);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "Escape closed the dialog");
    assert_eq!(light(&app), (120.0, 30.0));
    assert_eq!((app.session.active().unwrap().revision, history(&app)), (revision, steps));
}

#[test]
fn the_preview_choice_is_kept_for_the_next_opening_after_ok_and_cancel() {
    let mut app = app_with_shadows();
    let ctx = app.ctx().clone();
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "preview", json!(false));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app, 3);
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    assert!(!dialog(&app, id).is_previewing(), "OK keeps Preview off");

    set(&mut app, id, "preview", json!(true));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    passes(&mut app, 2);
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    assert!(dialog(&app, id).is_previewing(), "Cancel keeps the final Preview");
}

/// Each dialog keeps its own choice: Global Light's Preview off leaves Scale Effects' on, and the other way round.
#[test]
fn global_light_and_scale_effects_keep_their_own_preview_choice() {
    let mut app = app_with_shadows();
    let ctx = app.ctx().clone();
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "preview", json!(false));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    passes(&mut app, 2);

    let id = open(&mut app, SCALE_EFFECTS).unwrap();
    assert!(dialog(&app, id).is_previewing(), "Scale Effects keeps its own Preview");
    set(&mut app, id, "preview", json!(false));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    passes(&mut app, 2);

    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "preview", json!(true));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    passes(&mut app, 2);
    let id = open(&mut app, SCALE_EFFECTS).unwrap();
    assert!(!dialog(&app, id).is_previewing(), "Global Light's choice does not reach Scale Effects");
}

/// On a large document the preview runs on a proxy reduced by k, which shrinks the layers but not the effects' distances
/// and sizes (they are in document pixels), so a 6 px shadow would show 6 * k px away. Global Light and Scale Effects
/// re-render effects, so they preview at full resolution, where the preview is what OK applies.
#[test]
fn effect_dialogs_preview_at_full_resolution() {
    for (command, params) in [(GLOBAL_LIGHT, json!({"angle": 30, "altitude": 30})), (SCALE_EFFECTS, json!({"scale": 50}))] {
        for k in [2, 4, 8] {
            assert_eq!(preview_factor(command, &params, k), 1, "{command} at k = {k}");
        }
    }
}

/// With no document open, Global Light sets the light for new documents: that form of the dialog has no Preview box,
/// as there is no canvas to preview on (#14674 review).
#[test]
fn with_no_document_the_dialog_has_no_preview_box() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert!(app.session.active().is_none());
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    passes(&mut app, 2);
    assert!(!dialog(&app, id).is_previewing(), "no Preview box without a document");
}

/// OK in the no-document dialog, which has no Preview box, neither reads nor writes the saved Preview choice: the next
/// opening with a document still starts with Preview on (#14674 review).
#[test]
fn the_no_document_dialog_leaves_the_saved_preview_choice_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let ctx = app.ctx().clone();
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    set(&mut app, id, "angle", json!(60.0));
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    passes(&mut app, 3);
    assert_eq!(app.session.prefs().global_light.angle, 60.0, "OK set the light for new documents");

    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let id = open(&mut app, GLOBAL_LIGHT).unwrap();
    passes(&mut app, 2);
    assert!(dialog(&app, id).is_previewing(), "the dialog with a document still starts with Preview on");
}
