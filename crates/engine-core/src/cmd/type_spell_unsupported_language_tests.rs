use serde_json::json;

use crate::{EngineError, session};

/// `edit.checkSpelling` is enabled with any open document, also one without type layers.
fn open() -> crate::Session {
    let mut s = session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s
}

/// #23877: `suggest` named a language the build has no dictionary for and answered `"correct": true`, so an agent read
/// an unchecked word as spelled correctly. A language the caller names explicitly is a parameter: refuse it instead.
#[test]
fn suggest_refuses_a_language_without_a_dictionary() {
    let mut s = open();
    for tag in ["fr", "fr-FR", "en_US", ""] {
        let r = s.execute("edit.checkSpelling", json!({"action": "suggest", "word": "bonjour", "language": tag}));
        assert!(r.is_err(), "{tag:?} answered {r:?}");
        let Err(EngineError::BadParams { msg, .. }) = r else { panic!("{tag:?}: {r:?}") };
        assert!(msg.contains("fr") || msg.contains("en_US") || msg.contains("language"), "{tag:?}: {msg}");
    }
    assert!(s.execute("edit.checkSpelling", json!({"action": "suggest", "word": "bonjour", "language": true})).is_err(), "a language that is not a tag string");
}

/// The tags this build does have keep answering, and say which dictionary answered.
#[test]
fn suggest_checks_a_supported_language_and_names_its_dictionary() {
    let mut s = open();
    let english = s.execute("edit.checkSpelling", json!({"action": "suggest", "word": "recieve"})).unwrap();
    assert_eq!((english["correct"].clone(), english["language"].clone()), (json!(false), json!("en-US")));
    assert!(!english["suggestions"].as_array().unwrap().is_empty());
    let german = s.execute("edit.checkSpelling", json!({"action": "suggest", "word": "Orthographie", "language": "de-DE"})).unwrap();
    assert_eq!(german["language"], "de");
    assert_eq!(german["languageName"], "German: 2006 Reform");
    assert_eq!(german["correct"], true);
}
