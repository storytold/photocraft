//! #16851: real local edits and publication, without a filesystem or external editor.
use super::*;

fn source(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name":"Source","width":12,"height":8,"depth":depth,"background":"#c04080"})).unwrap();
    s
}

#[test]
fn untouched_capture_and_local_undo_never_change_source_history() {
    let mut s = source(8);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    s.execute(ENTER, json!({})).unwrap();
    assert!(!s.is_enabled("workspace.image.undo"));
    assert!(!s.is_enabled("image.adjustments.invert"));
    for id in ["document.inspect", "session.inspect", "command.list", "document.pixel", "file.approveMemory"] {
        assert_eq!(s.image_workspace_command_refusal(id), None, "{id}");
    }
    assert!(s.execute("document.inspect", json!({})).is_ok());
    s.execute("workspace.image.rotate", json!({})).unwrap();
    assert_eq!(s.image_workspace_document().unwrap().size.width, 8);
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    s.execute("workspace.image.undo", json!({})).unwrap();
    assert!(!s.image_workspace_dirty());
    assert!(!s.execute(LEAVE, json!({})).unwrap()["changed"].as_bool().unwrap());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn dirty_result_is_a_single_native_embedded_history_step_at_all_depths() {
    for depth in [8, 16, 32] {
        let mut s = source(depth);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        s.execute(ENTER, json!({})).unwrap();
        s.execute("workspace.image.crop", json!({"x":-2,"y":-1,"width":16,"height":10})).unwrap();
        let result = s.execute(LEAVE, json!({})).unwrap();
        assert_eq!(result["changed"], true);
        let st = s.active().unwrap();
        assert_eq!(st.doc.id, before.id);
        assert_eq!((st.doc.mode, st.doc.depth, st.doc.size), (before.mode, before.depth, before.size));
        assert_eq!(st.history.past_len(), history + 1);
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let photocraft_doc::LayerContent::Smart(object) = &layer.content else { panic!("not an embedded smart object") };
        let photocraft_doc::SmartSource::Embedded { file_name, bytes } = &object.source else { panic!("not embedded") };
        let embedded = photocraft_io::import(file_name, bytes).unwrap().document;
        assert_eq!((embedded.mode, embedded.depth), (before.mode, before.depth), "embedded edit retains native samples too");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.layers.len(), before.layers.len());
        s.execute("edit.redo", json!({})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        s.execute(ENTER, json!({})).unwrap();
        assert_eq!(s.image_workspace_document().unwrap().size.width, 16);
        assert_eq!(s.execute(LEAVE, json!({})).unwrap()["changed"], false);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn closed_source_identity_cannot_retarget_reopened_saved_document() {
    let mut s = source(16);
    let saved = (*s.active().unwrap().doc).clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    s.close(0).unwrap();
    s.add_document(saved.clone(), None);
    let reopened = s.active().unwrap().doc.clone();
    s.execute(LEAVE, json!({})).unwrap();
    assert_eq!(s.documents().len(), 2);
    assert!(Arc::ptr_eq(&s.documents()[0].doc, &reopened));
    assert_ne!(s.active().unwrap().doc.id, saved.id);
    assert_eq!(s.active().unwrap().doc.name, "Untitled-1");
    assert!(s.active().unwrap().is_dirty());
    assert!(s.active().unwrap().path.is_none());
    assert!(!s.image_workspace_dirty());
    assert!(s.active().unwrap().doc.background().is_some());
    assert_eq!(s.active().unwrap().doc.resolution_dpi, 72.0);
    assert_eq!(s.active().unwrap().doc.size.width, 8);
}

#[test]
fn opening_a_file_cannot_reuse_the_draft_recovery_id() {
    let mut s = source(8);
    s.execute(ENTER, json!({})).unwrap();
    let draft = s.image_workspace_document().unwrap().clone();
    assert_ne!(s.active().unwrap().doc.id, draft.id);
    s.add_document((*draft).clone(), None);
    assert_ne!(s.active().unwrap().doc.id, draft.id);
}

#[test]
fn invalid_crop_leaves_local_result_and_source_untouched() {
    let mut s = source(8);
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    assert!(s.execute("workspace.image.crop", json!({"width":0,"height":8})).is_err());
    assert!(Arc::ptr_eq(s.image_workspace_document().unwrap(), &local));
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &before));
    assert!(!s.image_workspace_dirty());
}

#[test]
fn a_new_source_resets_versions_but_same_source_and_no_document_keep_the_session() {
    let mut s = source(8);
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 2);
    s.execute(LEAVE, json!({})).unwrap();
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 2);
    s.execute(LEAVE, json!({})).unwrap();
    s.execute("file.new", json!({"name":"Different","width":5,"height":3,"background":"#204080"})).unwrap();
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 1);
    assert_eq!(s.image_workspace_document().unwrap().size.width, 5);
    s.close(1).unwrap();
    s.close(0).unwrap();
    s.execute(LEAVE, json!({})).unwrap();
    let tabs = s.documents().len();
    s.close(0).unwrap();
    // An inactive leave cannot resurrect a tab from its retained image.
    assert_eq!(s.execute(LEAVE, json!({})).unwrap()["changed"], false);
    assert_eq!(s.documents().len(), tabs - 1);
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 1);
    assert_eq!(s.image_workspace_document().unwrap().size.width, 5);
}

#[test]
fn cmyk_sixteen_bit_capture_and_centered_native_return_keep_source_identity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":500,"height":400,"mode":"cmyk","depth":16,"background":"#c02828"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    let captured = s.image_workspace_document().unwrap();
    assert_eq!((captured.mode, captured.depth), (before.mode, before.depth));
    assert_eq!(captured.layers.len(), 1);
    s.execute("workspace.image.crop", json!({"x":50,"y":0,"width":400,"height":400})).unwrap();
    s.execute(LEAVE, json!({})).unwrap();
    let state = s.active().unwrap();
    assert_eq!((state.doc.id, state.doc.mode, state.doc.depth), (before.id, before.mode, before.depth));
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let bounds = photocraft_compose::layer_bounds(layer, state.doc.bounds());
    assert_eq!(bounds, photocraft_geom::Rect::new(50, 0, 450, 400));
}

#[test]
fn explicit_discard_keeps_source_and_clears_only_local_edits() {
    let mut s = source(8);
    let original = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    s.execute("workspace.image.discard", json!({})).unwrap();
    assert!(!s.image_workspace_active());
    assert!(!s.image_workspace_dirty());
    assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(s.image_workspace_document().unwrap().size.width, 12);
}

#[test]
fn malformed_workspace_options_are_errors_without_source_or_local_mutation() {
    let mut s = source(8);
    let original = s.active().unwrap().doc.clone();
    assert!(s.execute(ENTER, json!(false)).is_err());
    assert!(!s.image_workspace_active());
    s.execute(ENTER, json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    for (id, params) in [
        (LEAVE, json!({"unknown":true})),
        ("workspace.image.discard", json!(3)),
        ("workspace.image.rotate", json!({"direction":12})),
        ("workspace.image.flip", json!({"axis":"diagonal"})),
        ("workspace.image.version", json!({"index":u64::MAX})),
        ("workspace.image.crop", json!({"width":-1,"height":0})),
        ("workspace.image.download", json!({"path":"not-a-png.jpg"})),
    ] {
        assert!(s.execute(id, params).is_err(), "{id}");
    }
    assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
    assert!(Arc::ptr_eq(&local, s.image_workspace_document().unwrap()));
    assert!(s.image_workspace_active());
}

#[test]
fn explicit_png_download_preserves_native_working_image_and_source() {
    let mut s = source(32);
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    let revision = s.image_workspace_revision();
    let history = s.image_workspace.as_ref().unwrap().working.active().unwrap().history.past_len();
    let dirty = s.image_workspace_dirty();
    let pixels = photocraft_compose::render(&local, local.bounds()).px.clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.png");
    s.execute("workspace.image.download", json!({"path":path})).unwrap();
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let result = photocraft_io::import("result.png", &bytes).unwrap().document;
    assert_eq!((result.size.width, result.size.height), (8, 12));
    assert_eq!(s.image_workspace_revision(), revision);
    assert_eq!(s.image_workspace_dirty(), dirty);
    assert_eq!(s.image_workspace.as_ref().unwrap().working.active().unwrap().history.past_len(), history);
    assert_eq!(photocraft_compose::render(s.image_workspace_document().unwrap(), local.bounds()).px, pixels);
    assert_eq!(s.image_workspace_document().unwrap().depth, local.depth);
    assert_eq!(s.image_workspace_document().unwrap().layers.len(), local.layers.len());
    assert!(Arc::ptr_eq(&local, s.image_workspace_document().unwrap()));
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
}

fn queued(s: &mut Session) -> crate::jobs::JobId {
    s.set_cooperative_jobs(true);
    s.set_job_step_budget(std::time::Duration::ZERO);
    match s.start(LEAVE, json!({})).unwrap() {
        crate::jobs::Started::Job(id) => id,
        other => panic!("expected actual queued placement: {other:?}"),
    }
}
fn finish(s: &mut Session, id: crate::jobs::JobId) -> crate::jobs::JobEvent {
    s.set_job_step_budget(std::time::Duration::from_millis(50));
    for _ in 0..1000 {
        if let Some(event) = s.poll_jobs().into_iter().find(|event| event.id == id) {
            return event;
        }
    }
    panic!("queued placement did not finish");
}

#[test]
fn actual_queued_apply_keeps_draft_until_success_and_rejects_duplicate_apply() {
    let mut s = source(16);
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    let id = queued(&mut s);
    let receipt = s.image_workspace_publication_receipt().unwrap();
    assert!(!s.image_workspace_publication_succeeded(&receipt));
    assert!(s.image_workspace_active() && s.image_workspace_dirty() && s.image_workspace_publishing());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert!(s.start(LEAVE, json!({})).is_err());
    assert!(!s.is_enabled("workspace.image.rotate"));
    assert!(matches!(finish(&mut s, id).outcome, crate::jobs::JobOutcome::Done(_)));
    assert!(!s.image_workspace_active() && !s.image_workspace_dirty() && !s.image_workspace_publishing());
    assert!(s.image_workspace_publication_succeeded(&receipt));
    assert!(Arc::ptr_eq(&local, s.image_workspace_document().unwrap()));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn actual_cancelled_job_keeps_result_for_retry_and_discard_cancels_only_its_job() {
    let mut s = source(8);
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let id = queued(&mut s);
    assert!(s.cancel_job(id));
    assert!(s.image_workspace_active() && s.image_workspace_dirty());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    let retry = queued(&mut s);
    assert!(matches!(finish(&mut s, retry).outcome, crate::jobs::JobOutcome::Done(_)));
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let id = queued(&mut s);
    let discarded_receipt = s.image_workspace_publication_receipt().unwrap();
    s.execute("workspace.image.discard", json!({})).unwrap();
    assert!(s.job(id).is_none());
    assert!(!s.image_workspace_publication_succeeded(&discarded_receipt));
    let published = s.active().unwrap().doc.clone();
    s.execute("file.new", json!({"width":5,"height":7})).unwrap();
    s.execute(ENTER, json!({})).unwrap();
    for _ in 0..5 {
        s.poll_jobs();
    }
    assert!(s.image_workspace_active());
    assert_eq!(s.image_workspace_document().unwrap().size.width, 5);
    assert!(Arc::ptr_eq(&published, &s.documents()[0].doc));
}

#[test]
fn queued_result_cannot_apply_to_closed_and_reopened_source_identity() {
    let mut s = source(8);
    let saved = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let id = queued(&mut s);
    s.close(0).unwrap();
    s.add_document((*saved).clone(), None);
    let reopened = s.active().unwrap().doc.clone();
    s.poll_jobs();
    assert!(s.job(id).is_none());
    assert!(Arc::ptr_eq(&reopened, &s.active().unwrap().doc));
    assert!(s.image_workspace_active() && s.image_workspace_dirty());
    s.execute(LEAVE, json!({})).unwrap();
    assert_eq!(s.documents().len(), 2);
    assert!(Arc::ptr_eq(&reopened, &s.documents()[0].doc));
}

#[test]
fn actual_failed_apply_retains_draft_and_retries_after_target_changes() {
    let mut s = source(8);
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let id = queued(&mut s);
    // A trusted internal writer can change the target while a worker owns its old snapshot.
    s.edit("Concurrent internal edit", |doc, _| {
        doc.name = "Newer source".into();
        Ok(())
    })
    .unwrap();
    let changed = s.active().unwrap().doc.clone();
    assert!(!matches!(finish(&mut s, id).outcome, crate::jobs::JobOutcome::Done(_)));
    assert!(Arc::ptr_eq(&changed, &s.active().unwrap().doc));
    assert!(s.image_workspace_active() && s.image_workspace_dirty());
    let retry = queued(&mut s);
    assert!(matches!(finish(&mut s, retry).outcome, crate::jobs::JobOutcome::Done(_)));
    assert_eq!(s.active().unwrap().doc.name, "Newer source");
}

#[test]
fn layered_capture_refreshes_after_a_source_edit() {
    let mut s = source(8);
    s.edit("Authored translucent overlay", |doc, active| {
        let mut layer =
            photocraft_doc::Layer::new("Overlay", photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::rgb(0.1, 0.7, 0.3))));
        layer.opacity = 0.5;
        *active = Some(layer.id);
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x":2,"y":1,"width":5,"height":4})).unwrap();
    let source = s.active().unwrap().doc.clone();
    let expected = photocraft_compose::render(&source, source.bounds()).to_rgba8();
    let history = s.active().unwrap().history.past_len();
    s.execute(ENTER, json!({})).unwrap();
    let captured = s.image_workspace_document().unwrap().clone();
    assert_eq!(captured.layers.len(), 1);
    assert!(captured.selection.is_none());
    assert_eq!(photocraft_compose::render(&captured, captured.bounds()).to_rgba8(), expected);
    assert!(Arc::ptr_eq(&source, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);
    s.execute(LEAVE, json!({})).unwrap();
    s.execute(ENTER, json!({})).unwrap();
    assert!(Arc::ptr_eq(&captured, s.image_workspace_document().unwrap()));
    s.execute(LEAVE, json!({})).unwrap();
    s.edit("Hide source overlay", |doc, _| {
        doc.layers.last_mut().unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    let hidden = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    let refreshed = s.image_workspace_document().unwrap();
    assert!(!Arc::ptr_eq(&captured, refreshed));
    assert_eq!(photocraft_compose::render(refreshed, refreshed.bounds()).to_rgba8(), photocraft_compose::render(&hidden, hidden.bounds()).to_rgba8());
    assert!(Arc::ptr_eq(&hidden, &s.active().unwrap().doc));
    assert_eq!(s.image_workspace_versions().len(), 1);
}

#[test]
fn choosing_capture_and_redoing_it_does_not_publish_or_duplicate_versions() {
    let mut s = source(8);
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    s.execute("workspace.image.version", json!({"index":0})).unwrap();
    assert!(!s.image_workspace_dirty());
    s.execute("workspace.image.undo", json!({})).unwrap();
    s.execute("workspace.image.redo", json!({})).unwrap();
    assert_eq!(s.image_workspace_versions().len(), 2);
    assert_eq!(s.execute(LEAVE, json!({})).unwrap()["changed"], false);
}

#[test]
fn transparent_and_partial_alpha_survive_capture_flip_and_png_download() {
    let mut s = source(16);
    s.edit("Transparent fixture", |doc, active| {
        let mut layer = photocraft_doc::Layer::raster("Alpha", doc.pixel_format());
        crate::pixels_mut(&mut layer)?.write_pixel(0, 0, &[0.2, 0.4, 0.8, 0.5]);
        *active = Some(layer.id);
        doc.layers = vec![layer].into();
        Ok(())
    })
    .unwrap();
    s.execute(ENTER, json!({})).unwrap();
    let alpha = |doc: &Document| photocraft_compose::render(doc, doc.bounds()).px.iter().map(|p| (p[3] * 255.0).round() as u8).collect::<Vec<_>>();
    let mut expected = vec![0; 12 * 8];
    expected[0] = 128;
    assert_eq!(alpha(s.image_workspace_document().unwrap()), expected);
    s.execute("workspace.image.flip", json!({"axis":"horizontal"})).unwrap();
    expected.swap(0, 11);
    assert_eq!(alpha(s.image_workspace_document().unwrap()), expected);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alpha.png");
    s.execute("workspace.image.download", json!({"path":path})).unwrap();
    let result = photocraft_io::import("alpha.png", &std::fs::read(path).unwrap()).unwrap().document;
    assert_eq!(alpha(&result), expected);
}
