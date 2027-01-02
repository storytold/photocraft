//! Deselect in Puppet Warp leaves the pins and the document mask intact (#31183).
use super::*;
use crate::shortcut_dispatch::tests::{app_harness, tap};

#[test]
fn deselect_preserves_the_document_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width":100,"height":80, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 30, 80, 50), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();

    app.session.execute("select.rect", json!({"x":10,"y":10,"width":80,"height":60})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx, "edit.puppetWarp").unwrap();
    let pins = vec![Pin::new(point([30.0, 40.0]), point([30.0, 40.0])), Pin::new(point([60.0, 40.0]), point([60.0, 40.0]))];
    session_apply(&mut app, PinEdit::replace(&[], pins.clone(), "Pins")).unwrap();
    session_apply(&mut app, PinEdit::Select(vec![0, 1])).unwrap();
    let mut h = app_harness(app);
    tap(&mut h, egui::Key::D, egui::Modifiers::COMMAND);
    let session = &h.state().distort.puppet.as_ref().unwrap().warp;
    assert!(session.selected().is_empty());
    assert_eq!(session.pins(), pins);
    assert!(h.state().session.active().unwrap().doc.selection.is_some());
}
