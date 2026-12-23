//! Closing a document lets go of it whether or not the Layers panel is drawn afterwards: the panel's kept model holds
//! the document it showed, and with it every pixel.

use std::sync::{Arc, Weak};

use egui_kittest::Harness;
use photocraft_doc::Document;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The app without the Histogram panel, whose count holds the document on a thread of its own.
fn app(auto_show_home: bool) -> AppHarness {
    let mut session = Session::new();
    session.edit_prefs(|prefs| prefs.general.auto_show_home_screen = auto_show_home);
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    crate::panel_docking::show_panel(h.state_mut(), "histogram", Some(false)).unwrap();
    crate::panel_docking::show_panel(h.state_mut(), "layers", Some(true)).unwrap();
    h.run_steps(6);
    h
}

fn new_document(h: &mut AppHarness) -> Weak<Document> {
    h.state_mut().run("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    h.run_steps(6);
    Arc::downgrade(&h.state().session.active().unwrap().doc)
}

/// Closes document `index`, freeing the session's part of it here rather than on the release thread.
fn close(h: &mut AppHarness, index: usize) {
    drop(h.state_mut().session.close(index).expect("an open document"));
    h.run_steps(6);
}

#[test]
fn the_last_document_is_released_under_the_home_screen() {
    let mut h = app(true);
    let doc = new_document(&mut h);
    close(&mut h, 0);
    assert!(h.state_mut().home_screen_up());
    assert_eq!(doc.strong_count(), 0);
}

#[test]
fn the_last_document_is_released_in_the_empty_workspace() {
    let mut h = app(false);
    let doc = new_document(&mut h);
    close(&mut h, 0);
    assert!(!h.state_mut().home_screen_up());
    assert_eq!(doc.strong_count(), 0);
}

/// Closes a document that the Layers panel showed before it was hidden, with `others` more documents open.
fn close_behind_a_hidden_panel(others: usize) {
    let mut h = app(false);
    for _ in 0..others {
        new_document(&mut h);
    }
    let doc = new_document(&mut h);
    crate::panel_docking::show_panel(h.state_mut(), "layers", Some(false)).unwrap();
    h.run_steps(6);
    close(&mut h, others);
    assert_eq!(h.state().session.documents().len(), others);
    assert_eq!(doc.strong_count(), 0);
}

#[test]
fn the_last_document_is_released_while_the_layers_panel_is_hidden() {
    close_behind_a_hidden_panel(0);
}

#[test]
fn one_of_two_documents_is_released_while_the_layers_panel_is_hidden() {
    close_behind_a_hidden_panel(1);
}

/// Object Selection's finder holds the document whose pixels it analysed.
#[test]
fn the_object_finder_of_the_last_document_goes_with_it() {
    let mut h = app(false);
    let doc = new_document(&mut h);
    crate::object_finder::refresh(h.state_mut());
    assert!(h.state().object_finder.is_some());
    close(&mut h, 0);
    assert!(h.state().object_finder.is_none());
    assert_eq!(doc.strong_count(), 0);
}
