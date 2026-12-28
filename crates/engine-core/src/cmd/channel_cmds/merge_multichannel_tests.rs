//! #32100: Merge Channels makes a Multichannel document from two or more grayscale documents:
//! one channel per document, named `Alpha 1` to `Alpha N`, with the documents' gray levels and only
//! `Alpha 1` visible. The documents used close, the others stay open.

use serde_json::json;

use super::super::view::ChannelTarget;
use crate::Session;

/// Opens an 8x8 grayscale document named `name` at `depth`, filled with the gray `level` (0..255).
fn open(s: &mut Session, name: &str, depth: u32, level: u8) {
    let v = f64::from(level) / 255.0;
    let p = json!({"name": name, "width": 8, "height": 8, "mode": "grayscale", "depth": depth, "background": "backgroundColor", "backgroundColor": [v, v, v]});
    s.execute("file.new", p).unwrap();
}

/// The gray level channel `k` of the active document shows at (1, 1): its stored ink inverted.
fn level(s: &Session, k: usize) -> f32 {
    (1.0 - s.active().unwrap().doc.channels[k].surface.pixel(1, 1)[0]) * 255.0
}

#[test]
fn two_documents_merge_into_a_multichannel_document() {
    for depth in [8, 16] {
        let mut s = crate::session();
        s.execute("file.new", json!({"name": "other size", "width": 9, "height": 8, "mode": "grayscale"})).unwrap();
        open(&mut s, "dark", depth, 40);
        open(&mut s, "light", depth, 200);
        assert!(s.is_enabled("channel.merge"), "{depth} bit: two matching documents are enough");
        s.execute("channel.merge", json!({"mode": "multichannel"})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.mode, photocraft_color::ColorMode::Multichannel, "{depth} bit");
        assert_eq!(st.doc.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Alpha 1", "Alpha 2"], "{depth} bit");
        // In the order they were opened, as Merge Channels picks them without `documents` (#32095).
        assert!((level(&s, 0) - 40.0).abs() < 0.6 && (level(&s, 1) - 200.0).abs() < 0.6, "{depth} bit: {} {}", level(&s, 0), level(&s, 1));
        let v = &st.channel_view;
        assert_eq!((v.alpha_shown(0), v.alpha_shown(1)), (true, false), "{depth} bit: only Alpha 1 is visible");
        assert_eq!(v.target, ChannelTarget::Alpha(0), "{depth} bit");
        let names: Vec<&str> = s.documents().iter().map(|d| d.doc.name.as_str()).collect();
        assert_eq!(names.len(), 2, "{depth} bit: the two sources closed: {names:?}");
        assert_eq!(names[0], "other size", "{depth} bit");
        assert_eq!(st.history.entries(), ["Merge Channels"], "{depth} bit");
    }
}

/// Explicit `documents` give the channel order, and only the documents named close.
#[test]
fn explicit_documents_become_the_channels_in_their_order() {
    let mut s = crate::session();
    for (name, level) in [("a", 10), ("b", 120), ("c", 250)] {
        open(&mut s, name, 8, level);
    }
    s.execute("channel.merge", json!({"mode": "multichannel", "documents": [2, 0]})).unwrap();
    assert_eq!(s.active().unwrap().doc.channels.len(), 2);
    assert!((level(&s, 0) - 250.0).abs() < 0.6 && (level(&s, 1) - 10.0).abs() < 0.6);
    assert_eq!(s.documents().iter().map(|d| d.doc.name.as_str()).filter(|n| *n == "b").count(), 1, "b stays open");
}

/// One document is not enough, and nothing closes.
#[test]
fn multichannel_needs_two_documents() {
    let mut s = crate::session();
    open(&mut s, "a", 8, 10);
    assert!(!s.is_enabled("channel.merge"));
    let err = s.execute("channel.merge", json!({"mode": "multichannel", "documents": [0]})).unwrap_err().to_string();
    assert!(err.contains("2"), "{err}");
    assert_eq!(s.documents().len(), 1);
}

/// In 32 bit Merge Channels offers what it offers today: it still waits for three documents and
/// refuses Multichannel.
#[test]
fn thirty_two_bit_documents_keep_todays_merge() {
    let mut s = crate::session();
    open(&mut s, "a", 32, 10);
    open(&mut s, "b", 32, 120);
    let why = s.disabled_reason("channel.merge").expect("two 32-bit documents fill no mode");
    assert!(why.contains("three"), "{why}");
    let err = s.execute("channel.merge", json!({"mode": "multichannel", "documents": [0, 1]})).unwrap_err().to_string();
    assert!(err.contains("32"), "{err}");
    assert_eq!(s.documents().len(), 2, "nothing closed");
}

/// A source another job is still working on is refused before anything is read or closed, rather
/// than merged from its old pixels and closed under the job (review on #34304).
#[test]
fn a_source_with_a_running_job_is_refused() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut s = crate::session();
    open(&mut s, "busy", 8, 40);
    open(&mut s, "idle", 8, 200);
    s.set_active(0);
    let gate = Arc::new(AtomicBool::new(false));
    let open_gate = gate.clone();
    let started = s
        .start_job(
            "test.slow",
            json!({}),
            "Slow",
            true,
            move |job| {
                while !open_gate.load(Ordering::Relaxed) {
                    job.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .unwrap();
    let crate::jobs::Started::Job(job) = started else { panic!("ran inline") };
    s.set_active(1);
    let result = s.execute("channel.merge", json!({"mode": "multichannel"}));
    let open_docs = s.documents().len();
    gate.store(true, Ordering::Relaxed);
    s.wait_job(job).unwrap();
    let err = result.expect_err("the busy source is refused").to_string();
    assert!(err.contains("busy") && err.contains("still running"), "{err}");
    assert_eq!(open_docs, 2, "nothing closed");
}

/// Without `mode` the merge is RGB, which two documents can't fill: the refusal points at
/// Multichannel, which they can (review on #34304). In 32 bit Multichannel isn't offered, so no hint.
#[test]
fn a_call_without_mode_points_at_multichannel() {
    let mut s = crate::session();
    open(&mut s, "a", 8, 10);
    open(&mut s, "b", 8, 120);
    let err = s.execute("channel.merge", json!({})).unwrap_err().to_string();
    assert!(err.contains(r#""mode":"multichannel""#), "{err}");
    assert_eq!(s.documents().len(), 2, "nothing closed");
    let mut s = crate::session();
    open(&mut s, "a", 32, 10);
    open(&mut s, "b", 32, 120);
    let err = s.execute("channel.merge", json!({})).unwrap_err().to_string();
    assert!(!err.contains("multichannel"), "{err}");
}
