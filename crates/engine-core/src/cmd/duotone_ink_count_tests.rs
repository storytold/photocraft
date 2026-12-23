//! #29022: `image.mode.duotone` refuses more than four inks, with an error that names the four-ink limit, for every
//! `type`, and refuses an empty `inks` list. Either way the document is left as it was: same mode, same inks, no new
//! History state, also on a document that is already Duotone. No `inks`, and lists of one to four inks, work as before.

use serde_json::{Value, json};

use crate::Session;
use photocraft_color::ColorMode;

fn grayscale() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": "grayscale"})).unwrap();
    s
}

fn inks(n: usize) -> Value {
    Value::Array((0..n).map(|i| json!({"name": format!("Ink {}", i + 1), "color": "#336699"})).collect())
}

/// The document's mode, its inks' names and how many History states there are.
fn state(s: &Session) -> (ColorMode, Vec<String>, usize) {
    let st = s.active().unwrap();
    let names = st.doc.duotone.as_ref().map(|d| d.inks.iter().map(|i| i.name.clone()).collect()).unwrap_or_default();
    (st.doc.mode, names, st.history.past_len())
}

/// `params` is refused, the error saying `says`, and the document is left as it was.
fn refused(s: &mut Session, params: Value, says: &str) {
    let before = state(s);
    let err = s.execute("image.mode.duotone", params.clone()).unwrap_err().to_string();
    assert!(err.contains(says), "{params}: {err}");
    assert_eq!(state(s), before, "{params}: the document is unchanged");
}

#[test]
fn more_than_four_inks_are_refused_for_every_type() {
    for kind in ["monotone", "duotone", "tritone", "quadtone"] {
        let mut s = grayscale();
        refused(&mut s, json!({"type": kind, "inks": inks(5)}), "four inks");
    }
}

#[test]
fn an_empty_ink_list_is_refused() {
    let mut s = grayscale();
    refused(&mut s, json!({"type": "monotone", "inks": []}), "at least one ink");
}

#[test]
fn a_duotone_document_keeps_its_inks_when_refused() {
    let mut s = grayscale();
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    refused(&mut s, json!({"type": "quadtone", "inks": inks(5)}), "four inks");
    refused(&mut s, json!({"type": "duotone", "inks": []}), "at least one ink");
}

#[test]
fn no_inks_and_one_to_four_inks_still_work() {
    let mut s = grayscale();
    s.execute("image.mode.duotone", json!({"type": "tritone"})).unwrap();
    assert_eq!(state(&s).1.len(), 3);
    for n in 1..=4 {
        let mut s = grayscale();
        s.execute("image.mode.duotone", json!({"type": "quadtone", "inks": inks(n)})).unwrap();
        assert_eq!(state(&s).1.len(), 4, "{n} inks given, the rest filled as before");
    }
}
