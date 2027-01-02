use craft::behavior::kurbo::Rect as DocRect;
use craft::behavior::{EditEvent, GestureId, Mixed};

use super::*;

#[path = "slice_line_pattern_tests.rs"]
mod slice_line_pattern_tests;

#[path = "options_empty_name_tests.rs"]
mod options_empty_name_tests;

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

#[test]
fn send_to_back_keeps_the_moved_slice_selected_only_if_it_is_visible() {
    for (lower, visible) in [([0, 0, 80, 30], true), ([0, 0, 40, 60], false)] {
        let mut app = app();
        let other = app.run("slice.new", json!({"rect": lower})).unwrap()["slice"].as_u64().unwrap() as u32;
        let moved = app.run("slice.new", json!({"rect": [0, 0, 40, 60]})).unwrap()["slice"].as_u64().unwrap() as u32;
        select_stored(&mut app, Some(u64::from(moved)));
        assert_eq!(selected_target(&app), Some(SliceTarget::Stored(moved)));

        run_command(&mut app, SliceCommand::SendToBack);
        assert_eq!(number_of(&app, other), Some(1));
        assert_eq!(selected_target(&app), visible.then_some(SliceTarget::Stored(moved)));
        run_command(&mut app, SliceCommand::Delete);
        let slices = &app.session.active().unwrap().doc.slices;
        assert!(slices.get(other).is_some());
        assert_eq!(slices.get(moved).is_some(), !visible);
    }
}
