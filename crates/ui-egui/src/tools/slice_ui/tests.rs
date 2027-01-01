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

/// #34653: a one-pixel move opens an auto slice on the left, changing the user's slice number.
#[test]
fn undo_and_redo_follow_the_moved_slice_and_delete_targets_it_after_undo() {
    let mut app = app();
    let before = DocRect::new(0.0, 0.0, 40.0, 30.0);
    draw(&mut app, before);
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    let original = number_of(&app, id).unwrap();
    let after = DocRect::new(1.0, 0.0, 41.0, 30.0);
    apply(&mut app, SliceEvent::moved(original, EditEvent::commit(GestureId::new(1), Mixed::Same(before), after)));
    let moved = number_of(&app, id).unwrap();
    assert_ne!(moved, original);

    for (command, number) in [("edit.undo", original), ("edit.redo", moved), ("edit.undo", original)] {
        app.run(command, json!({})).unwrap();
        assert_eq!(app.ui.slices.selected, Some(number), "{command} should follow the slice's new number");
        assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));
    }
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    assert!(app.session.active().unwrap().doc.slices.get(id).is_none());
}

#[test]
fn undo_restores_a_stored_selection_after_complete_coverage() {
    let mut app = app();
    let rect = json!({"rect": [0, 0, 40, 30]});
    app.run("slice.new", rect.clone()).unwrap();
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    select_at(&mut app, [5.0, 5.0]);
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));

    app.run("slice.new", rect).unwrap();
    assert_eq!(selected_target(&app), None, "the covering slice must not inherit the selection");
    for command in ["edit.undo", "edit.redo", "edit.undo"] {
        app.sync_views();
        app.run(command, json!({})).unwrap();
        let expected = (command == "edit.undo").then_some(SliceTarget::Stored(id));
        assert_eq!(selected_target(&app), expected, "{command}");
    }
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    assert!(app.session.active().unwrap().doc.slices.get(id).is_none());
}

#[test]
fn undo_restores_a_stored_selection_after_nudging_it_under_another_slice() {
    let mut app = app();
    app.ui.tool = Tool::Slice;
    app.run("slice.new", json!({"rect": [0, 0, 10, 30]})).unwrap();
    app.run("slice.new", json!({"rect": [10, 0, 10, 30]})).unwrap();
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    select_at(&mut app, [5.0, 5.0]);
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));

    assert!(nudge(&mut app, 10.0, 0.0));
    assert_eq!(selected_target(&app), None);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)), "edit.undo must restore the moved slice");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(selected_target(&app), None);
}

#[test]
fn switching_documents_clears_selection_even_when_slice_numbers_and_ids_match() {
    let mut app = app();
    let rect = DocRect::new(0.0, 0.0, 40.0, 30.0);
    draw(&mut app, rect);
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    draw(&mut app, rect);
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));

    app.run("document.activate", json!({"document": 0})).unwrap();
    assert_eq!(selected_target(&app), None);
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    assert!(app.session.active().unwrap().doc.slices.get(id).is_some());
    app.run("document.activate", json!({"document": 1})).unwrap();
    assert_eq!(selected_target(&app), None, "switching back does not revive the selection");

    // A tab can activate a different document before the next frame sync.
    select_stored(&mut app, Some(u64::from(id)));
    assert!(app.session.set_active(0));
    assert_eq!(selected_target(&app), None);
    assert!(app.session.set_active(1));
    app.sync_views();
    assert_eq!(selected_target(&app), None);

    // A fresh selection made in the new tab before the next frame belongs there.
    assert!(app.session.set_active(0));
    assert!(select_for_menu(&mut app, 1));
    app.sync_views();
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));
}

#[test]
fn a_reused_number_does_not_transfer_selection_between_auto_and_stored_slices() {
    let mut app = app();
    assert!(select_for_menu(&mut app, 1));
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(selected_target(&app), Some(SliceTarget::Auto(1)), "the layout did not change");
    app.session.saved_to("renamed.psd".into());
    app.sync_views();
    assert_eq!(selected_target(&app), Some(SliceTarget::Auto(1)), "Save As is still the same document");
    let result = app.run("slice.new", json!({"rect": [0, 0, 40, 30]})).unwrap();
    assert_eq!(selected_target(&app), None, "the auto slice was replaced");
    select_stored(&mut app, result["slice"].as_u64());
    assert!(matches!(selected_target(&app), Some(SliceTarget::Stored(_))));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(selected_target(&app), None, "the user slice is gone");

    assert!(select_for_menu(&mut app, 1));
    apply(&mut app, SliceEvent::Command(SliceCommand::Promote));
    assert!(matches!(selected_target(&app), Some(SliceTarget::Stored(_))), "explicit promotion keeps the new slice selected");
}

/// A script's two steps run between view syncs. Even an identical replacement is a new slice.
#[test]
fn a_script_reusing_the_deleted_slice_id_does_not_select_the_replacement() {
    let mut app = app();
    draw(&mut app, DocRect::new(0.0, 0.0, 40.0, 30.0));
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));

    let steps = json!([["slice.delete", {"slice": id}], ["slice.new", {"rect": [0, 0, 40, 30]}]]);
    let reply = app.run("file.scripts.browse", json!({"steps": steps})).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["results"][1]["result"]["slice"], id);
    assert_eq!(selected_target(&app), None);
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    assert!(app.session.active().unwrap().doc.slices.get(id).is_some());
}

#[test]
fn slices_from_guides_does_not_select_a_grid_cell_with_the_old_id() {
    let mut app = app();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 50})).unwrap();
    draw(&mut app, DocRect::new(10.0, 10.0, 40.0, 30.0));
    let id = app.session.active().unwrap().doc.slices.list[0].id;
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));

    apply(&mut app, SliceEvent::Command(SliceCommand::FromGuides));
    let grid = app.session.active().unwrap().doc.slices.clone();
    assert_eq!(grid.list.len(), 2);
    assert!(grid.get(id).is_some());
    assert_eq!(selected_target(&app), None);
    apply(&mut app, SliceEvent::Command(SliceCommand::Delete));
    assert_eq!(app.session.active().unwrap().doc.slices, grid);
}
