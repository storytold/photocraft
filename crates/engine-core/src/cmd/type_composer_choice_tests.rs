//! #31541: `type.setStyle` chooses the line composer of a paragraph, and `type.info` reports it.

use serde_json::{Value, json};

use crate::Session;

const TEXT: &str = "Typography is the craft of arranging type to make written language legible, readable and appealing when displayed.\nJustification, hyphenation and leading shape the texture of a paragraph, and so do its line breaks.\nEnd";

/// The composer of each paragraph, and where each line starts.
fn shown(info: &Value) -> (Vec<bool>, Vec<u64>) {
    let list = |key: &str| info[key].as_array().unwrap().clone();
    let composers = list("paragraphs").iter().map(|p| p["style"]["every_line_composer"].as_bool().unwrap()).collect();
    (composers, list("lines").iter().map(|l| l["start"].as_u64().unwrap()).collect())
}

#[test]
fn the_composer_is_set_for_every_paragraph_in_one_step_and_changes_the_breaks() {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white", "resolution": 72})).unwrap();
    let made = s.execute("type.create", json!({"box": [8, 8, 260, 280], "text": TEXT, "size": 14, "font": "Inter"})).unwrap();
    let (composers, single) = shown(&s.execute("type.info", json!({"layer": made["layer"]})).unwrap());
    assert!(composers.iter().all(|every| !every), "new text is single-line");

    let states = |s: &Session| s.active().unwrap().history.entries().to_vec();
    let before = states(&s).len();
    // Without a range or a layer: the selected type layer, all of it.
    let (composers, together) = shown(&s.execute("type.setStyle", json!({"everyLineComposer": true})).unwrap());
    assert!(composers.iter().all(|every| *every), "{composers:?}");
    assert_ne!(together, single, "the lines are weighed together");
    assert_eq!(states(&s).len(), before + 1);
    assert_eq!(states(&s).last().unwrap(), "Set Paragraph Style");

    s.execute("type.setStyle", json!({"everyLineComposer": "single"})).unwrap_err();
    assert_eq!(states(&s).len(), before + 1, "a refused value changes nothing");

    // One paragraph alone, then all back to today's breaks.
    let (composers, _) = shown(&s.execute("type.setStyle", json!({"layer": made["layer"], "range": [0, 1], "everyLineComposer": false})).unwrap());
    assert_eq!((composers.first(), composers.last()), (Some(&false), Some(&true)), "{composers:?}");
    let (_, back) = shown(&s.execute("type.setStyle", json!({"everyLineComposer": false})).unwrap());
    assert_eq!(back, single);
}
