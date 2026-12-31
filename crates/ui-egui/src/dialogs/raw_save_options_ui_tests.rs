//! Save a Copy as raw pixels (#31049, #29377): the type is in Save a Copy's list only, picking it
//! asks Raw Options with the measured defaults, OK writes the pixels after the header, Cancel
//! writes nothing, and a document that kept its file's header gets it back unchanged.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;
/// The files the app's writer was given: path and bytes.
type Written = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// An app with no document, the real exporter, a writer that keeps what it is given and file
/// dialogs the test answers, under a harness whose passes run the dialog host.
fn harness() -> (H, Arc<ScriptedFiles>, Written) {
    let files = Arc::new(ScriptedFiles::held());
    let written: Written = Default::default();
    let w = written.clone();
    let services = crate::Services {
        export: Some(Box::new(|doc: &photocraft_doc::Document, path: &str, settings: &ExportSettings| {
            photocraft_io::export(doc, path, &settings.io_options()).map(|r| (r.bytes, r.warnings)).map_err(|e| e.to_string())
        })),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            w.borrow_mut().push((path.to_string(), bytes.to_vec()));
            Ok(())
        })),
        files: Some(files.clone()),
        ..Default::default()
    };
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let h = Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 800.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    (h, files, written)
}

/// A new document of `w` × `h` px in `mode` at `depth` bits, filled with `color`.
fn new_document(h: &mut H, w: u32, height: u32, mode: &str, depth: u32, color: [f32; 3]) {
    let p = json!({"width": w, "height": height, "mode": mode, "depth": depth, "background": "backgroundColor", "backgroundColor": color});
    h.state_mut().run("file.new", p).unwrap();
}

/// File › Save a Copy, answered with `path` in the file dialog.
fn save_a_copy_to(h: &mut H, files: &ScriptedFiles, path: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.saveACopy", json!({})).unwrap();
    files.answer(Picked::Paths(vec![PathBuf::from(path)])).expect("the Save a Copy dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

/// The save types the newest file dialog offers: (name, first extension).
fn offered(h: &mut H, files: &ScriptedFiles, command: &str) -> Vec<(String, String)> {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    let request = files.requests().pop().expect("a request");
    files.answer(Picked::Cancelled).expect("a dialog is open");
    h.state_mut().poll_file_dialog();
    request.filters.into_iter().map(|f| (f.name.clone(), f.extensions[0].clone())).collect()
}

fn dialog(h: &H) -> Option<DialogId> {
    h.state().framework.dialogs.open_dialogs().iter().find(|d| d.key.as_deref() == Some(KIND)).map(|d| d.id)
}

fn fields(h: &H) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    open.iter().find(|d| d.key.as_deref() == Some(KIND)).and_then(|d| d.fields.clone()).expect("Raw Options is open")
}

fn set(h: &mut H, key: &str, value: Value) -> Result<(), String> {
    let (id, ctx) = (dialog(h).expect("Raw Options is open"), h.ctx.clone());
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).map_err(|e| e.to_string());
    h.run_steps(3);
    set
}

fn ok(h: &mut H) {
    let id = dialog(h).expect("Raw Options is open");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
}

/// Whether the control labelled `label` is greyed out (a field's caption carries the same label, so any of them counts).
fn greyed(h: &H, label: &str) -> bool {
    let mut nodes = h.query_all_by_label(label).peekable();
    assert!(nodes.peek().is_some(), "{label} is shown");
    nodes.any(|node| node.accesskit_node().is_disabled())
}

/// The last journaled step, when it is a Save a Copy.
fn copy_step(h: &H) -> Option<Value> {
    h.state().session.journal.last().filter(|(id, _)| id == "file.saveACopy").map(|(_, step)| step.clone())
}

#[test]
fn the_type_is_in_save_a_copys_list_for_the_documents_the_writer_holds_and_never_in_save_as() {
    let raw = ("Photoshop Raw".to_string(), "raw".to_string());
    for (mode, depth, in_copy) in
        [("rgb", 8, true), ("grayscale", 8, true), ("rgb", 16, false), ("grayscale", 16, false), ("rgb", 32, false), ("cmyk", 8, false), ("lab", 8, false)]
    {
        let (mut h, files, _) = harness();
        new_document(&mut h, 8, 8, mode, depth, [1.0, 1.0, 1.0]);
        assert_eq!(offered(&mut h, &files, "file.saveACopy").contains(&raw), in_copy, "Save a Copy, {mode}/{depth}");
        assert!(!offered(&mut h, &files, "file.saveAs").iter().any(|(_, ext)| ext == "raw"), "Save As, {mode}/{depth}");
    }
}

#[test]
fn picking_the_type_asks_with_the_measured_defaults_and_ok_writes_header_and_pixels() {
    let (mut h, files, written) = harness();
    // The measured document: 64 × 48 px, RGB at 8 bits.
    new_document(&mut h, 64, 48, "rgb", 8, [1.0, 0.0, 0.0]);
    save_a_copy_to(&mut h, &files, "out/copy.raw");
    assert!(written.borrow().is_empty(), "nothing is written before OK");
    let f = fields(&h);
    assert_eq!(
        [&f["fileType"], &f["fileCreator"], &f["header"], &f["transparency"], &f["order"]],
        [&json!("PRAW"), &json!("8BIM"), &json!(0), &json!(false), &json!("interleaved")]
    );
    for (label, off) in [("File Type", true), ("File Creator", true), ("Header (bytes)", false), ("Save Transparency", true)] {
        assert_eq!(greyed(&h, label), off, "{label}");
    }
    assert!(h.query_by_label("Interleaved Order").is_some() && h.query_by_label("Non-interleaved Order").is_some());
    assert!(h.query_by_label_contains("does not store the image mode or size").is_some(), "the note that mode and size are not stored");
    set(&mut h, "header", json!(32768)).unwrap();
    ok(&mut h);
    assert!(dialog(&h).is_none());
    let written = written.borrow();
    let [(path, bytes)] = &written[..] else { panic!("one file is written, not {}", written.len()) };
    assert_eq!(path, "out/copy.raw");
    assert_eq!(bytes.len(), 41984, "32768 header bytes and 9216 pixel bytes");
    assert!(bytes[32768..].chunks(3).all(|px| px == [255, 0, 0]), "R, G, B per pixel");
    assert_eq!(copy_step(&h), Some(json!({"path": "out/copy.raw", "rawHeader": 32768, "rawInterleaved": true})));
    assert!(!h.state().session.active().unwrap().path.is_some(), "a copy gives the document no file");
}

#[test]
fn non_interleaved_order_writes_plane_after_plane() {
    let (mut h, files, written) = harness();
    new_document(&mut h, 64, 48, "rgb", 8, [1.0, 0.0, 0.0]);
    save_a_copy_to(&mut h, &files, "out/planar.raw");
    set(&mut h, "order", json!("planar")).unwrap();
    ok(&mut h);
    let written = written.borrow();
    let bytes = &written[0].1;
    assert_eq!(bytes.len(), 9216);
    let (r, rest) = bytes.split_at(3072);
    assert!(r.iter().all(|v| *v == 255) && rest.iter().all(|v| *v == 0), "all R, then all G, then all B");
    assert_eq!(copy_step(&h), Some(json!({"path": "out/planar.raw", "rawHeader": 0, "rawInterleaved": false})));
}

#[test]
fn cancel_writes_nothing_and_records_nothing() {
    let (mut h, files, written) = harness();
    new_document(&mut h, 8, 8, "grayscale", 8, [0.5, 0.5, 0.5]);
    save_a_copy_to(&mut h, &files, "out/copy.raw");
    let id = dialog(&h).expect("Raw Options is open");
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(3);
    assert!(dialog(&h).is_none());
    assert!(written.borrow().is_empty());
    assert_eq!(copy_step(&h), None);
}

#[test]
fn the_header_takes_0_to_32768_and_nothing_longer_is_written() {
    let (mut h, files, written) = harness();
    new_document(&mut h, 8, 8, "grayscale", 8, [1.0, 1.0, 1.0]);
    save_a_copy_to(&mut h, &files, "out/copy.raw");
    // A value set from outside the form is refused past the range, and the field keeps what it had.
    for past in [32769, 99_999_999, -1] {
        assert!(set(&mut h, "header", json!(past)).is_err(), "{past}");
        assert_eq!(fields(&h)["header"], json!(0), "{past}");
    }
    set(&mut h, "header", json!(32768)).unwrap();
    ok(&mut h);
    assert_eq!(written.borrow()[0].1.len(), 32768 + 64);
}

#[test]
fn a_document_the_writer_cannot_hold_gets_the_message_and_no_dialog_or_file() {
    for (mode, depth, expect) in [("rgb", 16, "8 bits"), ("lab", 8, "Grayscale and RGB")] {
        let (mut h, files, written) = harness();
        new_document(&mut h, 8, 8, mode, depth, [1.0, 1.0, 1.0]);
        save_a_copy_to(&mut h, &files, "out/copy.raw");
        assert!(dialog(&h).is_none(), "{mode}/{depth}");
        let app = h.state();
        assert!(
            app.ui.status_error && app.ui.status.contains("raw pixels can't hold this document yet") && app.ui.status.contains(expect),
            "{}",
            app.ui.status
        );
        assert!(written.borrow().is_empty());
    }
    // An alpha channel: its place in the file was not measured.
    let (mut h, files, written) = harness();
    new_document(&mut h, 8, 8, "rgb", 8, [1.0, 1.0, 1.0]);
    h.state_mut().run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    save_a_copy_to(&mut h, &files, "out/copy.raw");
    assert!(dialog(&h).is_none());
    assert!(h.state().ui.status.contains("alpha and spot channels"), "{}", h.state().ui.status);
    assert!(written.borrow().is_empty());
}

#[test]
fn a_recorded_step_plays_back_without_the_dialog() {
    let (mut h, _, written) = harness();
    new_document(&mut h, 64, 48, "rgb", 8, [0.0, 0.0, 1.0]);
    h.state_mut().replay_save("file.saveACopy", &json!({"path": "out/replayed.raw", "rawHeader": 5, "rawInterleaved": false})).unwrap();
    assert!(dialog(&h).is_none());
    let written = written.borrow();
    let bytes = &written[0].1;
    assert_eq!(bytes.len(), 5 + 9216);
    assert!(bytes[..5 + 6144].iter().all(|v| *v == 0) && bytes[5 + 6144..].iter().all(|v| *v == 255), "the header, R and G planes, then B");
}

#[test]
fn save_as_to_a_raw_name_still_fails_as_an_unknown_format() {
    let (mut h, _, written) = harness();
    new_document(&mut h, 8, 8, "rgb", 8, [1.0, 1.0, 1.0]);
    let err = h.state_mut().save_as(Some("out/doc.raw".into())).unwrap_err();
    assert!(err.contains("unknown file format"), "{err}");
    assert!(written.borrow().is_empty());
}

/// #29377, end to end: the 164-byte file opened through Raw Options with Retain When Saving
/// ticked saves back to 164 identical bytes; opened without it, to its last 64 bytes.
#[test]
fn the_kept_header_is_shown_greyed_and_written_back_unchanged() {
    let mut file = vec![255u8; 100];
    file.extend((0..64u32).map(|i| (i * 4) as u8));
    for (case, retain) in [("ticked", true), ("unticked", false)] {
        let dir = std::env::temp_dir().join(format!("photocraft-raw-save-options-{}-{case}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("measured.bin").to_string_lossy().into_owned();
        std::fs::write(&source, &file).unwrap();
        let (mut h, files, written) = harness();
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.openAs", json!({"path": source, "as": "raw"})).unwrap();
        h.run_steps(3);
        let open = h.state().framework.dialogs.open_dialogs().iter().find(|d| d.key.as_deref() == Some(crate::dialogs::raw_options_ui::KIND)).map(|d| d.id);
        let open = open.expect("Raw Options is open");
        for (key, value) in [("width", json!(8)), ("height", json!(8)), ("header", json!(100)), ("retain", json!(retain))] {
            if key == "retain" && !retain {
                continue;
            }
            h.state_mut().framework.dialogs.set_json_field(&ctx, open, key, value).unwrap();
            h.run_steps(3);
        }
        crate::dialogs::testing::confirm(h.state_mut(), open).unwrap();
        h.run_steps(3);
        assert_eq!(h.state().session.documents().len(), 1, "{case}");

        save_a_copy_to(&mut h, &files, "out/copy.raw");
        let f = fields(&h);
        assert_eq!(f["header"], json!(if retain { 100 } else { 0 }), "{case}");
        assert_eq!(greyed(&h, "Header (bytes)"), retain, "{case}");
        assert_eq!(h.query_by_label_contains("kept from the opened file").is_some(), retain, "{case}");
        ok(&mut h);
        let written = written.borrow();
        let bytes = &written[0].1;
        if retain {
            assert_eq!(bytes[..], file[..], "164 identical bytes");
            assert_eq!(copy_step(&h), Some(json!({"path": "out/copy.raw", "rawInterleaved": true})), "the kept header is not a recorded choice");
        } else {
            assert_eq!(bytes[..], file[100..], "the last 64 bytes");
        }
        assert_eq!(std::fs::read(&source).unwrap(), file, "the source is untouched");
    }
}
