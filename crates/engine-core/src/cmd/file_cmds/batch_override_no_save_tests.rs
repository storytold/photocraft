//! #23111: a folder Batch with Override Action "Save As" Commands on and an action that holds
//! no Save step plays the action on every file and closes each one without saving, instead of
//! refusing to start.

use super::*;
use std::cell::RefCell;

/// The action of the reference measurement: one step that adds a guide, no Save step.
fn guide_steps() -> Value {
    json!([["view.newGuide", {"orientation": "horizontal", "position": 10}]])
}

thread_local! {
    static OBSERVED_GUIDES: RefCell<Vec<Vec<f64>>> = const { RefCell::new(Vec::new()) };
}

/// Records each scratch document's horizontal guides after its action played, so a test can see
/// the action really ran on every input.
fn observe_guides(s: &Session) {
    let guides = s.active().map(|st| st.doc.guides.horizontal.clone()).unwrap_or_default();
    OBSERVED_GUIDES.with(|seen| seen.borrow_mut().push(guides));
}

fn tmp(name: &str) -> String {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("photocraft-batch-override-{name}-{id}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// Writes a solid-colour PNG of `w × h` and returns its path.
fn png(dir: &str, name: &str, w: u32, h: u32, color: &str) -> String {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": color})).unwrap();
    let path = join(dir, name);
    save_doc(&s.active().unwrap().doc, &path, None).unwrap();
    path
}

/// Decodes a Batch error log: UTF-16 BE behind its BOM.
fn batch_log(path: &str) -> String {
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(&[0xfe, 0xff]), "Batch log needs a UTF-16 BE BOM");
    let (pairs, remainder) = bytes[2..].as_chunks::<2>();
    assert!(remainder.is_empty(), "UTF-16 bytes must have even length");
    let words: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    String::from_utf16(&words).unwrap()
}

/// How many files the output folder holds; a folder that was never created holds none.
fn output_count(output: &str) -> usize {
    std::fs::read_dir(output).map(|entries| entries.count()).unwrap_or(0)
}

/// B1: Override on with an action that holds no Save step plays the action on every file and
/// closes each one without saving: no file is written, nothing fails, and the error log holds
/// only its start and end lines.
#[test]
fn override_without_a_save_step_plays_the_action_and_writes_nothing() {
    let dir = tmp("plays-nothing");
    let first = png(&dir, "first.png", 24, 24, "#ff0000");
    let second = png(&dir, "second.png", 24, 24, "#00ff00");
    let output = join(&dir, "out");
    let log = join(&dir, "errors.txt");
    OBSERVED_GUIDES.with(|seen| seen.borrow_mut().clear());
    let mut s = crate::session();
    s.batch_history_observer = Some(observe_guides);
    let result = s
        .execute("file.automate.batch", json!({"steps": guide_steps(), "input": [first, second], "output": output, "overrideSaveAs": true, "errorLog": log}))
        .unwrap();
    // The action played on every file: each scratch document carries the guide the step adds.
    let seen = OBSERVED_GUIDES.with(|seen| seen.borrow().clone());
    assert_eq!(seen.len(), 2, "{result}");
    for guides in &seen {
        assert_eq!(guides, &vec![10.0], "the action played on every file: {result}");
    }
    // Nothing is written and nothing fails; the log holds only its start and end lines.
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(output_count(&output), 0, "the output folder stays empty: {result}");
    assert_eq!(batch_log(&log), "Start Batch\r\n\r\nEnd Batch\r\n", "{result}");
}

/// An action that ends with Close leaves nothing open, which is no failure in a run that
/// writes nothing.
#[test]
fn override_without_a_save_step_accepts_an_action_that_closes_the_document() {
    let dir = tmp("closes-nothing");
    let first = png(&dir, "first.png", 24, 24, "#ff0000");
    let second = png(&dir, "second.png", 24, 24, "#00ff00");
    let output = join(&dir, "out");
    let mut s = crate::session();
    let result = s
        .execute("file.automate.batch", json!({"steps": [["view.newGuide", {"orientation": "horizontal", "position": 10}], ["file.close", {"save": "discard"}]], "input": [first, second], "output": output, "overrideSaveAs": true}))
        .unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(output_count(&output), 0, "the output folder stays empty: {result}");
}

/// B2 (control): the same run with Override off still saves every file into the destination
/// folder, as today.
#[test]
fn the_same_batch_without_override_still_saves_every_file() {
    let dir = tmp("override-off-saves");
    let first = png(&dir, "first.png", 24, 24, "#ff0000");
    let second = png(&dir, "second.png", 24, 24, "#00ff00");
    let output = join(&dir, "out");
    OBSERVED_GUIDES.with(|seen| seen.borrow_mut().clear());
    let mut s = crate::session();
    s.batch_history_observer = Some(observe_guides);
    let result =
        s.execute("file.automate.batch", json!({"steps": guide_steps(), "input": [first, second], "output": output, "overrideSaveAs": false})).unwrap();
    let seen = OBSERVED_GUIDES.with(|seen| seen.borrow().clone());
    assert_eq!(seen.len(), 2, "{result}");
    let outs = [join(&dir, "out/first.png"), join(&dir, "out/second.png")];
    assert_eq!(result["files"], json!(outs), "{result}");
    assert_eq!(result["errors"], json!([]), "{result}");
    for out in &outs {
        assert!(std::path::Path::new(out).exists(), "{out} was not written: {result}");
    }
}

/// Override on with an action that has a Save step behaves as today: the output is written.
#[test]
fn override_with_a_save_step_still_writes_the_output() {
    let dir = tmp("override-with-save");
    let first = png(&dir, "first.png", 24, 24, "#ff0000");
    let output = join(&dir, "out");
    let mut s = crate::session();
    let result = s
        .execute(
            "file.automate.batch",
            json!({"steps": [["view.newGuide", {"orientation": "horizontal", "position": 10}], ["file.save"]], "input": [first], "output": output, "overrideSaveAs": true}),
        )
        .unwrap();
    assert_eq!(result["files"], json!([join(&dir, "out/first.png")]), "{result}");
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(output_count(&output), 1, "{result}");
}

/// An action with Save steps cannot follow its own destinations when Override is off, as today.
/// Without the `overrideSaveAs` parameter at all the check never runs, also as today.
#[test]
fn save_steps_without_override_are_still_refused() {
    let dir = tmp("save-without-override");
    let first = png(&dir, "first.png", 24, 24, "#ff0000");
    let mut s = crate::session();
    let err = s
        .execute("file.automate.batch", json!({"steps": [["file.save"]], "input": [first], "output": join(&dir, "out"), "overrideSaveAs": false}))
        .unwrap_err();
    assert!(matches!(&err, EngineError::BadParams { msg, .. } if msg == "Batch cannot follow action Save destinations without Override Save As"), "{err}");
}

/// Opened Files keeps today's refusal of an Override run without a Save step: the reference
/// measurement covers the folder source only.
#[test]
fn opened_files_keeps_refusing_override_without_a_save_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    let err = s.execute("file.automate.batch", json!({"source": "open", "steps": guide_steps(), "overrideSaveAs": true})).unwrap_err();
    assert!(matches!(&err, EngineError::BadParams { msg, .. } if msg == "this recorded Batch requires a Save step in its action"), "{err}");
}
