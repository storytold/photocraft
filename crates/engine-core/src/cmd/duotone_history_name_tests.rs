//! #29021: Image › Mode › Duotone names its History state as the reference application does: "Duotone" when it
//! converts a Grayscale document, "Duotone Options" when it changes the inks of a document that is already Duotone,
//! also when the type changes. Undo of "Duotone Options" restores the previous inks, and the document stays Duotone.

use serde_json::json;

use crate::Session;
use photocraft_color::ColorMode;

/// A 32 x 24 Grayscale document.
fn grayscale() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": "grayscale"})).unwrap();
    s
}

/// How many History states there are, and the name of the newest.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

fn ink_names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.duotone.as_ref().expect("a Duotone document").inks.iter().map(|i| i.name.clone()).collect()
}

#[test]
fn converting_grayscale_is_named_duotone() {
    let mut s = grayscale();
    let (n, _) = history(&s);
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    assert_eq!(history(&s), (n + 1, Some("Duotone".to_owned())));
}

#[test]
fn changing_the_inks_of_a_duotone_document_is_named_duotone_options() {
    let mut s = grayscale();
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    let before = ink_names(&s);
    for (params, inks) in [(json!({"type": "duotone", "inks": [{"name": "Black"}, {"name": "Red", "color": "#ff0000"}]}), 2), (json!({"type": "tritone"}), 3)] {
        let (n, _) = history(&s);
        s.execute("image.mode.duotone", params).unwrap();
        assert_eq!(history(&s), (n + 1, Some("Duotone Options".to_owned())));
        assert_eq!(ink_names(&s).len(), inks);
    }
    // Undo of both ink changes brings back the converted inks, still in Duotone.
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Duotone);
    assert_eq!(ink_names(&s), before);
    assert_eq!(history(&s).1.as_deref(), Some("Duotone"));
}
