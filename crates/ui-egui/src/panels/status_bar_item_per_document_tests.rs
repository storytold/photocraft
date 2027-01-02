//! #27867: each document keeps its own status bar item, as in the reference application. A new document starts with the
//! item picked last in any document; picking adds no history step and leaves the document unchanged.

use craft::ui::bars::StatusItem;
use serde_json::{Value, json};

use super::chrome_ui::{set_status_item, status_item};
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn new_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
}

fn activate(app: &mut PhotocraftApp, index: usize) {
    app.run("document.activate", json!({"document": index})).unwrap();
    app.sync_views();
}

/// Picks `item` in the active document's status bar.
fn pick(app: &mut PhotocraftApp, item: StatusItem) {
    let active = app.session.active().map(|st| st.doc.id);
    set_status_item(&mut app.ui.chrome, active, item);
}

fn shown(app: &PhotocraftApp) -> StatusItem {
    status_item(&app.ui.chrome, app.session.active().map(|st| st.doc.id))
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} replies at once") };
    app.sync_views();
    reply
}

#[test]
fn each_document_shows_its_own_item_after_a_tab_switch() {
    let mut app = app();
    new_document(&mut app);
    new_document(&mut app);
    activate(&mut app, 0);
    pick(&mut app, StatusItem::LayerCount);
    activate(&mut app, 1);
    pick(&mut app, StatusItem::DocumentSizes);
    activate(&mut app, 0);
    assert_eq!(shown(&app), StatusItem::LayerCount, "A keeps its own item");
    activate(&mut app, 1);
    assert_eq!(shown(&app), StatusItem::DocumentSizes, "and B its own");
}

#[test]
fn a_new_document_starts_with_the_item_picked_last() {
    let mut app = app();
    new_document(&mut app);
    assert_eq!(shown(&app), StatusItem::DocumentDimensions, "the first document starts with Document Dimensions");
    pick(&mut app, StatusItem::CurrentTool);
    new_document(&mut app);
    assert_eq!(shown(&app), StatusItem::CurrentTool);
    // Picking in the new document leaves the first one alone, though the first had kept the item it started with.
    pick(&mut app, StatusItem::Efficiency);
    activate(&mut app, 0);
    assert_eq!(shown(&app), StatusItem::CurrentTool);
}

#[test]
fn a_document_that_never_picked_keeps_its_item_when_another_one_picks() {
    let mut app = app();
    new_document(&mut app);
    new_document(&mut app);
    // B is made after A and neither picked: a pick on B must not reach A.
    pick(&mut app, StatusItem::Timing);
    activate(&mut app, 0);
    assert_eq!(shown(&app), StatusItem::DocumentDimensions);
}

#[test]
fn closing_a_document_moves_no_item_to_another_one() {
    let mut app = app();
    for item in [StatusItem::LayerCount, StatusItem::DocumentSizes, StatusItem::Timing] {
        new_document(&mut app);
        pick(&mut app, item);
    }
    app.run("file.close", json!({"document": 0, "save": "discard"})).unwrap();
    app.sync_views();
    activate(&mut app, 0);
    assert_eq!(shown(&app), StatusItem::DocumentSizes, "the second document is first now and keeps its item");
    activate(&mut app, 1);
    assert_eq!(shown(&app), StatusItem::Timing);
}

#[test]
fn ui_set_and_inspect_act_on_the_active_document() {
    let mut app = app();
    // With no document they set and report the item the next document starts with.
    control(&mut app, "ui.set", json!({"statusInfo": "layers"}));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["statusInfo"], "layers");
    new_document(&mut app);
    assert_eq!(shown(&app), StatusItem::LayerCount);
    new_document(&mut app);
    control(&mut app, "ui.set", json!({"statusInfo": "sizes"}));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["statusInfo"], "sizes");
    activate(&mut app, 0);
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["statusInfo"], "layers", "the other document keeps its own");
}

#[test]
fn picking_adds_no_history_step_and_keeps_the_document_unchanged() {
    let mut app = app();
    new_document(&mut app);
    let (steps, dirty) = {
        let st = app.session.active().unwrap();
        (st.history.past_len(), st.is_dirty())
    };
    pick(&mut app, StatusItem::ScratchSizes);
    assert_eq!(control(&mut app, "ui.set", json!({"statusInfo": "profile"}))["ok"], true);
    assert_eq!(shown(&app), StatusItem::DocumentProfile);
    let st = app.session.active().unwrap();
    assert_eq!((st.history.past_len(), st.is_dirty()), (steps, dirty));
}

#[test]
fn the_item_picked_last_is_what_is_saved() {
    let mut app = app();
    new_document(&mut app);
    new_document(&mut app);
    pick(&mut app, StatusItem::MeasurementScale);
    activate(&mut app, 0);
    pick(&mut app, StatusItem::Efficiency);
    let saved = serde_json::to_value(&app.ui.chrome).unwrap();
    assert_eq!(saved["statusInfo"], "efficiency", "{saved}");
}

/// A document that takes a closed one's ID before the views follow (a reopened file keeps its saved ID) is another
/// document: it starts with the item picked last, not the closed one's.
#[test]
fn a_document_reopened_with_a_closed_ones_id_starts_with_the_item_picked_last() {
    let mut app = app();
    new_document(&mut app);
    new_document(&mut app);
    activate(&mut app, 0);
    pick(&mut app, StatusItem::LayerCount);
    activate(&mut app, 1);
    pick(&mut app, StatusItem::DocumentSizes);
    activate(&mut app, 0);
    let doc = (*app.session.active().unwrap().doc).clone();
    let index = app.session.active_index().unwrap();
    app.session.close(index);
    let reopened = app.session.add_document(doc.clone(), None);
    assert_eq!(app.session.documents()[reopened].doc.id, doc.id, "the reopened document keeps the ID");
    app.sync_views();
    assert_eq!(shown(&app), StatusItem::DocumentSizes, "not the closed document's Layer Count");
}
