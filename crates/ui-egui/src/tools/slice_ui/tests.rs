use craft::behavior::kurbo::Rect as DocRect;
use craft::behavior::{EditEvent, GestureId, Mixed};

use super::*;

#[path = "slice_line_pattern_tests.rs"]
mod slice_line_pattern_tests;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app
}

/// Slice Options on an auto slice: OK promotes it and sets the fields the dialog holds.
#[test]
fn slice_options_ok_promotes_an_auto_slice_and_sets_its_fields() {
    let mut app = app();
    // An empty document is one auto slice, number 1.
    app.ui.slices.selected = Some(1);
    let id = open_options(&mut app).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "name", json!("footer")).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    assert!(doc.slices.list.iter().any(|s| s.name == "footer"), "{:?}", doc.slices.list);
    assert_eq!(app.ui.slices.options, None);
}

/// #29415: Matte is stored, and the dialog shows it when it opens again, until another background replaces it.
#[test]
fn slice_options_keep_matte() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    app.ui.slices.selected = Some(1);
    let ctx = app.ctx().clone();
    for (chosen, stored) in
        [(json!("matte"), json!("matte")), (json!("#ffffff"), json!("#ffffff")), (json!("matte"), json!("matte")), (Value::Null, Value::Null)]
    {
        let id = open_options(&mut app).unwrap();
        app.framework.dialogs.set_json_field(&ctx, id, "background", chosen.clone()).unwrap();
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        let list = app.run("slice.list", json!({})).unwrap();
        assert_eq!(list["slices"][0]["background"], stored);
        let again = open_options(&mut app).unwrap();
        let shown = app.framework.dialogs.get_by_id::<SliceOptionsDialog>(again).unwrap().options().background;
        assert_eq!(shown == SliceBackground::Matte, chosen == json!("matte"), "opened again after {chosen}");
        crate::dialogs::testing::cancel(&mut app, again).unwrap();
    }
}

/// #7770: the slice under a later one is drawn as pieces; a Move commit on one piece moves the whole
/// slice by the piece's edge deltas.
#[test]
fn dragging_a_piece_moves_the_whole_covered_slice() {
    let mut app = app();
    app.run("slice.new", json!({"rect": [0, 0, 60, 60]})).unwrap();
    app.run("slice.new", json!({"rect": [40, 40, 20, 20]})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let first = doc.slices.list[0].id;
    let pieces: Vec<_> = slices::resolve(&doc).into_iter().filter(|r| r.id == Some(first)).collect();
    assert!(pieces.len() > 1, "the first slice is covered into pieces");
    let piece = &pieces[1];
    let before = to_doc_rect(piece.rect);
    let after = DocRect::new(before.x0 + 5.0, before.y0, before.x1 + 5.0, before.y1);
    apply(&mut app, SliceEvent::moved(piece.number, EditEvent::commit(GestureId::new(1), Mixed::Same(before), after)));
    let doc = app.session.active().unwrap().doc.clone();
    assert_eq!(doc.slices.list[0].rect, photocraft_geom::Rect::new(5, 0, 65, 60));
    assert_eq!(app.ui.slices.preview, None);
}

/// #23875 review: a drag preview belongs to the document that began it. Switching to another
/// document neither shows that preview on the newly active document's same-numbered slice nor
/// keeps it once the drag's own document is no longer active; the interrupted drag is cancelled
/// with a status message (#23977 review).
#[test]
fn a_slice_drag_preview_belongs_to_its_document() {
    let mut app = app();
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app.session.set_active(0);
    app.run("slice.new", json!({"rect": [10, 10, 40, 40]})).unwrap();
    let first = app.session.documents()[0].doc.id;
    let doc = app.session.documents()[0].doc.clone();
    let stored = slices::resolve(&doc).into_iter().find(|r| r.id.is_some()).expect("the stored slice resolves");
    let number = stored.number;
    let before = to_doc_rect(stored.rect);
    let proposed = DocRect::new(before.x0 + 10.0, before.y0, before.x1 + 10.0, before.y1);
    apply(&mut app, SliceEvent::moved(number, EditEvent::update(GestureId::new(1), proposed)));
    assert_eq!(app.ui.slices.preview, Some((first, number, proposed)));
    assert_eq!(items(&app).iter().find(|item| item.number == number).map(|item| item.rect), Some(proposed));

    // Another document becomes active: its same-numbered slice never shows the preview.
    app.session.set_active(1);
    let second = app.session.documents()[1].doc.id;
    assert_ne!(first, second);
    assert!(items(&app).iter().all(|item| item.rect != proposed), "the new active document shows its own slices");
    each_pass(&mut app);
    assert_eq!(app.ui.slices.preview, None, "the preview of the no longer active document is dropped");
    assert!(app.ui.status.contains("slice drag"), "the interrupted drag is reported: {:?}", app.ui.status);
    assert!(!app.ui.status_error, "a cancel is not an error");
    // The slice was not moved by the dropped preview.
    let after = app.session.documents()[0].doc.clone();
    let piece = slices::resolve(&after).into_iter().find(|r| r.number == number).expect("the stored slice resolves");
    assert_eq!(to_doc_rect(piece.rect), before, "the cancelled drag leaves the slice where it was");
}

/// #23977 review: only the document's own canvas runs the Slice tool. A click or drag in a
/// display-only view (a second canvas showing the same document, such as a New Window copy or an
/// inactive tile) must not clear the active slice selection or create a slice on the active
/// document.
#[test]
fn a_display_only_view_does_not_run_the_slice_tool() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "name": "Slices"}))?;
    app.run("slice.new", json!({"rect": [0, 0, 400, 300]}))?;
    app.ui.tool = Tool::SliceSelect;
    app.ui.slices.selected = Some(1);
    app.sync_views();
    let ctx = app.ctx().clone();
    let own = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(440.0, 340.0));
    let copy = own.translate(egui::vec2(480.0, 0.0));
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(960.0, 400.0)).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                let own_view = app.ui.views[0].clone();
                crate::canvas::canvas_view(app, ui, CanvasHost::main(0), own, own_view.clone(), true);
                // The same document in a document window of its own: a display-only copy.
                let secondary = CanvasHost { window: Some(1), ..CanvasHost::main(0) };
                crate::canvas::canvas_view(app, ui, secondary, copy, own_view, false);
            });
        },
        app,
    );
    h.run_steps(4);
    let at = copy.center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.slices.selected, Some(1), "a click in the display-only view leaves the selection alone");
    assert_eq!(h.state().session.active().unwrap().doc.slices.list.len(), 1, "a click creates no slice");

    // In Slice mode, a drag in the display-only view also leaves the active document alone.
    h.state_mut().ui.tool = Tool::Slice;
    h.run_steps(2);
    let from = copy.center() - egui::vec2(40.0, 30.0);
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerMoved(copy.center()));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: copy.center(), button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().session.active().unwrap().doc.slices.list.len(), 1, "a drag in the display-only view creates no slice");

    // The document's own canvas still selects: the guard is only the display-only copy.
    let own_at = own.center();
    h.state_mut().ui.tool = Tool::SliceSelect;
    h.state_mut().ui.slices.selected = None;
    h.run_steps(2);
    h.event(egui::Event::PointerMoved(own_at));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: own_at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: own_at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert_eq!(h.state().ui.slices.selected, Some(1), "the document's own canvas selects the slice");
    Ok(())
}
