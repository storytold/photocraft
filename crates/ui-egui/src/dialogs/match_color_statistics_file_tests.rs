//! Match Color's Load Statistics… and Save Statistics… (#25768).

use super::*;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{Color, ColorMode, Document, SampleType, Size};
use photocraft_engine::Session;
use photocraft_geom::Rect;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A two-coloured source (document 0) and a two-coloured target, the active document.
fn session() -> Session {
    let mut session = Session::new();
    for (name, colors) in [("Source", [[0.2, 0.35, 0.8, 1.0], [0.6, 0.8, 0.2, 1.0]]), ("Target", [[0.8, 0.5, 0.2, 1.0], [0.3, 0.4, 0.75, 1.0]])] {
        let mut doc = Document::with_background(name, Size::new(16, 16), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let surface = doc.layers[0].surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 8, 16), &colors[0]);
        surface.fill_rect(Rect::new(8, 0, 16, 16), &colors[1]);
        session.add_document(doc, None);
    }
    session
}

fn open() -> (AppHarness, DialogId) {
    open_with(session(), Default::default())
}

fn open_with(session: Session, services: crate::Services) -> (AppHarness, DialogId) {
    let mut app = PhotocraftApp::new(session, services);
    app.sync_views();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let id = super::open(h.state_mut(), MATCH_COLOR).unwrap();
    h.run_steps(4);
    (h, id)
}

fn set_source(h: &mut AppHarness, id: DialogId, index: &str) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "source", json!(index)).unwrap();
    h.run_steps(3);
}

fn sent(h: &AppHarness, id: DialogId) -> Value {
    command_params(MATCH_COLOR, h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields())
}

fn enabled(h: &AppHarness, role: Role, label: &str) -> bool {
    !h.get_by_role_and_label(role, label).accesskit_node().is_disabled()
}

fn source_shown(h: &AppHarness) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, "Source").value()
}

/// The target's pixels after the command ran with `params`.
fn applied(h: &mut AppHarness, params: Value) -> Vec<[f32; 4]> {
    h.state_mut().run(MATCH_COLOR, params).unwrap();
    photocraft_compose::flatten(&h.state().session.active().unwrap().doc).into_px()
}

#[test]
fn loaded_statistics_become_the_source_and_match_as_the_document_did() {
    let (mut live, live_id) = open();
    set_source(&mut live, live_id, "0");
    assert!(enabled(&live, Role::Button, "Save Statistics…"), "a document source can be saved");
    assert!(enabled(&live, Role::ComboBox, "Source Layer"));
    let file = rows::statistics_bytes(live.state_mut(), live_id).unwrap();
    let live_params = sent(&live, live_id);
    let expected = applied(&mut live, live_params);

    let (mut h, id) = open();
    assert!(enabled(&h, Role::Button, "Save Statistics…"), "Source None can be saved");
    assert_ne!(source_shown(&h).as_deref(), Some("Statistics File"));
    rows::take_statistics(h.state_mut(), id, "look.sta", &file).unwrap();
    h.run_steps(3);
    assert_eq!(source_shown(&h).as_deref(), Some("Statistics File"), "the loaded file is the selected source");
    assert!(!enabled(&h, Role::Button, "Save Statistics…"), "a statistics file is not saved again");
    assert!(!enabled(&h, Role::ComboBox, "Source Layer"), "a statistics file has no layers");
    assert!(enabled(&h, Role::Button, "Load Statistics…"));
    let params = sent(&h, id);
    assert!(params.get("source").is_none() && params.get("statisticsData").is_some(), "{params}");
    assert_eq!(applied(&mut h, params), expected, "the file matches as its source document did");
}

#[test]
fn choosing_a_document_again_stops_sending_the_loaded_statistics() {
    let (mut h, id) = open();
    set_source(&mut h, id, "0");
    let file = rows::statistics_bytes(h.state_mut(), id).unwrap();
    rows::take_statistics(h.state_mut(), id, "look.sta", &file).unwrap();
    h.run_steps(3);
    set_source(&mut h, id, "0");
    let params = sent(&h, id);
    assert_eq!(params["source"], json!(0));
    assert!(params.get("statisticsData").is_none(), "{params}");
    assert!(enabled(&h, Role::Button, "Save Statistics…"));
}

#[test]
fn a_damaged_statistics_file_is_refused_and_the_source_stays() {
    let (mut h, id) = open();
    set_source(&mut h, id, "0");
    let mut file = rows::statistics_bytes(h.state_mut(), id).unwrap();
    file.truncate(40);
    let error = rows::take_statistics(h.state_mut(), id, "look.sta", &file).unwrap_err();
    assert!(error.contains("look.sta"), "the error names the file: {error}");
    h.run_steps(3);
    assert_eq!(sent(&h, id)["source"], json!(0));
    assert_eq!(source_shown(&h).as_deref(), Some("Source"));
}

/// [`session`] with the left half of the source (when `source`) and of the target selected.
fn selected_session(source: bool) -> Session {
    let mut session = session();
    let select = |session: &mut Session| drop(session.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 16, "antiAlias": false})).unwrap());
    select(&mut session);
    if source {
        session.set_active(0);
        select(&mut session);
        session.set_active(1);
    }
    session
}

#[test]
fn a_loaded_file_starts_the_use_selection_boxes_as_its_source_document_did() {
    let (mut live, live_id) = open_with(selected_session(true), Default::default());
    set_source(&mut live, live_id, "0");
    let file = rows::statistics_bytes(live.state_mut(), live_id).unwrap();
    let live_params = sent(&live, live_id);
    assert_eq!((&live_params["useSelectionInSource"], &live_params["useSelectionInTarget"]), (&json!(true), &json!(true)), "{live_params}");
    let expected = applied(&mut live, live_params);

    let (mut h, id) = open_with(selected_session(true), Default::default());
    rows::take_statistics(h.state_mut(), id, "look.sta", &file).unwrap();
    h.run_steps(3);
    assert!(enabled(&h, Role::CheckBox, "Use Selection in Source to Calculate Colors"));
    let params = sent(&h, id);
    assert_eq!((&params["useSelectionInSource"], &params["useSelectionInTarget"]), (&json!(true), &json!(true)), "{params}");
    assert_eq!(applied(&mut h, params), expected, "selection is matched to selection, as with the document");

    // A file whose source had no selection has one set only: there is nothing for the source box to choose.
    let (mut whole, whole_id) = open_with(selected_session(false), Default::default());
    set_source(&mut whole, whole_id, "0");
    let file = rows::statistics_bytes(whole.state_mut(), whole_id).unwrap();
    rows::take_statistics(whole.state_mut(), whole_id, "whole.sta", &file).unwrap();
    whole.run_steps(3);
    assert!(!enabled(&whole, Role::CheckBox, "Use Selection in Source to Calculate Colors"));
    assert!(enabled(&whole, Role::CheckBox, "Use Selection in Target to Calculate Adjustment"));
    assert_eq!(sent(&whole, whole_id)["useSelectionInSource"], json!(false));
}

#[test]
fn the_source_menu_names_the_chosen_document_after_another_closes() {
    let mut session = session();
    session.add_document(Document::with_background("Third", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    let (mut h, id) = open_with(session, Default::default());
    set_source(&mut h, id, "1");
    assert_eq!(source_shown(&h).as_deref(), Some("Target"));
    h.state_mut().session.close(0);
    h.run_steps(3);
    assert_eq!(sent(&h, id)["source"], json!(0), "the index follows the document");
    assert_eq!(source_shown(&h).as_deref(), Some("Target"), "and the menu still names it");
}

#[test]
fn save_statistics_offers_only_the_statistics_type_and_asks_nothing_for_a_file_source() {
    let files = std::sync::Arc::new(craft::host::ScriptedFiles::held());
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = written.clone();
    let write: crate::services::WriteFn = Box::new(move |_, data| {
        *sink.borrow_mut() = data.to_vec();
        Ok(())
    });
    let (mut h, id) = open_with(session(), crate::Services { files: Some(files.clone()), write: Some(write), ..Default::default() });
    set_source(&mut h, id, "0");
    let file = rows::statistics_bytes(h.state_mut(), id).unwrap();
    let ctx = h.ctx.clone();
    rows::match_color_statistics_action(h.state_mut(), &ctx, id, rows::SAVE_STATISTICS);
    let asked = files.requests().pop().expect("the Save dialog is up");
    let types: Vec<Vec<String>> = asked.filters.iter().map(|f| f.extensions.clone()).collect();
    assert_eq!(types, [vec!["sta".to_string()]], "no document type to pick instead");

    // The file holds the source as it was at the press, whatever the dialog names when the picker is answered.
    set_source(&mut h, id, "1");
    assert_ne!(rows::statistics_bytes(h.state_mut(), id).unwrap(), file, "the other document measures differently");
    files.answer(craft::host::Picked::Saved { path: "look.sta".into(), file_type: None }).expect("the Save dialog is up");
    h.state_mut().poll_file_dialog();
    assert_eq!(*written.borrow(), file);
    assert!(files.open() == 0 && !h.state().file_dialog_open(), "the picker is answered: a second one could open");

    rows::take_statistics(h.state_mut(), id, "look.sta", &file).unwrap();
    let before = files.requests().len();
    rows::match_color_statistics_action(h.state_mut(), &ctx, id, rows::SAVE_STATISTICS);
    assert_eq!(files.requests().len(), before, "a statistics file is not saved again: no file is asked for");
}
