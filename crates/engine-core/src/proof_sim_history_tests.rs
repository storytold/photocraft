//! 32-bit Preview Options as a history step (#27407): the values are the document's, so its history carries them.

use serde_json::{Value, json};

use super::HdrPreview;
use crate::Session;

const CMD: &str = "view.thirtyTwoBitPreviewOptions";
const STEP: &str = "32-Bit Preview Options";

/// A session whose active document is a new 32-bit one filled with one colour.
fn session_32() -> Session {
    let mut s = crate::session();
    new_doc(&mut s, 32);
    s
}

fn new_doc(s: &mut Session, depth: u32) {
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "backgroundColor", "backgroundColor": [0.25, 0.5, 0.75]})).unwrap();
}

fn run(s: &mut Session, id: &str, params: Value) {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// The active document's preview values.
fn preview(s: &Session) -> HdrPreview {
    s.active().unwrap().doc.hdr_preview
}

fn values(exposure: f32, gamma: f32) -> HdrPreview {
    HdrPreview { highlight_compression: false, exposure, gamma }
}

/// How many history states the active document has behind it, and the name of the last.
fn history(s: &Session) -> (usize, Option<String>) {
    let h = &s.active().unwrap().history;
    (h.past_len(), h.undo_label().map(str::to_owned))
}

/// The active document's composite, as the bytes of its samples.
fn pixels(s: &Session) -> Vec<u32> {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.iter().flatten().map(|v| v.to_bits()).collect()
}

#[test]
fn the_command_adds_one_step_named_32_bit_preview_options() {
    let mut s = session_32();
    let (before, _) = history(&s);
    run(&mut s, CMD, json!({"exposure": 1}));
    assert_eq!(history(&s), (before + 1, Some(STEP.to_owned())));
    assert_eq!(preview(&s), values(1.0, 1.0));
}

#[test]
fn unchanged_values_still_add_a_step() {
    let mut s = session_32();
    let (before, _) = history(&s);
    // No params: the values the document has.
    run(&mut s, CMD, json!({}));
    assert_eq!(history(&s), (before + 1, Some(STEP.to_owned())));
    run(&mut s, CMD, json!({"method": "exposureGamma", "exposure": 0, "gamma": 1}));
    assert_eq!(history(&s), (before + 2, Some(STEP.to_owned())));
    assert_eq!(preview(&s), HdrPreview::default());
}

#[test]
fn undo_and_redo_move_the_preview_and_keep_the_pixels() {
    let mut s = session_32();
    let shown = pixels(&s);
    run(&mut s, CMD, json!({"method": "highlightCompression"}));
    let first = preview(&s);
    assert!(first.highlight_compression);
    run(&mut s, CMD, json!({"method": "exposureGamma", "exposure": 2, "gamma": 1.5}));
    assert_eq!(preview(&s), values(2.0, 1.5));

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(preview(&s), first, "undo: the previous method, Exposure and Gamma");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(preview(&s), HdrPreview::default(), "undo: the values the document started with");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(preview(&s), first);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(preview(&s), values(2.0, 1.5), "redo: the new values");
    assert_eq!(pixels(&s), shown, "only the display changes");
}

/// What the display reads follows the history too: the LUT of the CPU canvas and the display's signature.
#[test]
fn undo_takes_the_preview_off_the_display() {
    use crate::color_cmds::ColorExt;
    let mut s = session_32();
    let doc = |s: &Session| s.active().unwrap().doc.clone();
    let plain = s.color().display_signature_for(&doc(&s), None);
    run(&mut s, CMD, json!({"exposure": 2}));
    assert_eq!(s.color().hdr_preview(&doc(&s)), Some(values(2.0, 1.0)));
    assert_ne!(s.color().display_signature_for(&doc(&s), None), plain);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.color().hdr_preview(&doc(&s)), None);
    assert_eq!(s.color().display_signature_for(&doc(&s), None), plain);
}

#[test]
fn selecting_a_history_state_gives_its_preview() {
    let mut s = session_32();
    let (start, _) = history(&s);
    run(&mut s, CMD, json!({"exposure": 1}));
    run(&mut s, CMD, json!({"exposure": 2, "gamma": 2}));
    run(&mut s, CMD, json!({"method": "highlightCompression"}));
    let highlight = HdrPreview { highlight_compression: true, exposure: 2.0, gamma: 2.0 };
    for (state, want) in [(start, HdrPreview::default()), (start + 2, values(2.0, 2.0)), (start + 1, values(1.0, 1.0)), (start + 3, highlight)] {
        run(&mut s, "history.selectState", json!({"state": state}));
        assert_eq!(preview(&s), want, "state {state}");
    }
}

#[test]
fn undoing_a_later_pixel_edit_keeps_the_preview() {
    let mut s = session_32();
    run(&mut s, CMD, json!({"exposure": 2, "gamma": 1.5}));
    let shown = pixels(&s);
    run(&mut s, "image.adjustments.invert", json!({}));
    assert_ne!(pixels(&s), shown, "the edit changes pixels");
    assert_eq!(preview(&s), values(2.0, 1.5));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(pixels(&s), shown);
    assert_eq!(preview(&s), values(2.0, 1.5), "Undo took back the pixel edit, not the preview");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(preview(&s), HdrPreview::default());
}

#[test]
fn refused_runs_add_no_step() {
    let mut s = session_32();
    run(&mut s, CMD, json!({"exposure": 1}));
    let before = history(&s);
    s.execute(CMD, json!({"method": "nope", "exposure": 3})).unwrap_err();
    assert_eq!(history(&s), before);
    assert_eq!(preview(&s), values(1.0, 1.0), "a refused method changes no value");
    for depth in [8, 16] {
        new_doc(&mut s, depth);
        let before = history(&s);
        s.execute(CMD, json!({"exposure": 2})).unwrap_err();
        assert_eq!(history(&s), before, "{depth}-bit");
        assert_eq!(preview(&s), HdrPreview::default(), "{depth}-bit");
    }
}

#[test]
fn each_document_keeps_its_own_preview() {
    let mut s = session_32();
    run(&mut s, CMD, json!({"exposure": 2}));
    let first = s.active_index().unwrap();
    new_doc(&mut s, 32);
    let second = s.active_index().unwrap();
    assert_eq!(preview(&s), HdrPreview::default(), "a new document starts at Exposure 0 and Gamma 1");
    run(&mut s, CMD, json!({"exposure": -3, "gamma": 2}));
    assert!(s.set_active(first));
    assert_eq!(preview(&s), values(2.0, 1.0));
    assert!(s.set_active(second));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(preview(&s), HdrPreview::default());
    assert!(s.set_active(first));
    assert_eq!(preview(&s), values(2.0, 1.0), "Undo in the other document left this one");
    let before = history(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(history(&s).0 + 1, before.0);
    assert_eq!(preview(&s), HdrPreview::default());
}

/// Not measured in the reference: here a snapshot keeps the values it was taken with.
#[test]
fn a_snapshot_keeps_the_preview() {
    let mut s = session_32();
    run(&mut s, CMD, json!({"exposure": 2}));
    let snapshot = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].clone();
    run(&mut s, CMD, json!({"exposure": -1}));
    run(&mut s, "history.selectSnapshot", json!({"snapshot": snapshot}));
    assert_eq!(preview(&s), values(2.0, 1.0));
}

/// Not measured in the reference: here the step leaves a saved document unmodified, as a selection step does.
#[test]
fn the_step_does_not_mark_the_document_modified() {
    let mut s = session_32();
    let before = s.active().unwrap().doc.clone();
    let dirty = s.active().unwrap().is_dirty();
    run(&mut s, CMD, json!({"exposure": 2}));
    let st = s.active().unwrap();
    assert!(crate::damage::selection_only_change(&before, &st.doc));
    assert_eq!(st.is_dirty(), dirty);
    assert!(crate::damage::same_pixels(&before, &st.doc));
}
