//! #31541: `type.setStyle` chooses the line composer of a paragraph, and `type.info` reports it.

use serde_json::{Value, json};

use crate::Session;

const TEXT: &str = "Typography is the craft of arranging type to make written language legible, readable and appealing when displayed.\nJustification, hyphenation and leading shape the texture of a paragraph, and so do its line breaks.\nEnd";

/// The composer of each of the three paragraphs, from runs of (end, composer): neighbours with the same style can share one.
fn per_paragraph(runs: &[(usize, bool)]) -> Vec<bool> {
    let starts = std::iter::once(0).chain(TEXT.match_indices('\n').map(|(at, _)| at + 1));
    starts.map(|start| runs.iter().find(|(end, _)| start < *end).unwrap().1).collect()
}

/// The composer of each paragraph, and where each line starts.
fn shown(info: &Value) -> (Vec<bool>, Vec<u64>) {
    let list = |key: &str| info[key].as_array().unwrap().clone();
    let runs: Vec<(usize, bool)> =
        list("paragraphs").iter().map(|p| (p["end"].as_u64().unwrap() as usize, p["style"]["every_line_composer"].as_bool().unwrap())).collect();
    (per_paragraph(&runs), list("lines").iter().map(|l| l["start"].as_u64().unwrap()).collect())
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

    for wrong in [json!("single"), Value::Null] {
        s.execute("type.setStyle", json!({"everyLineComposer": wrong})).unwrap_err();
    }
    assert_eq!(states(&s).len(), before + 1, "a refused value changes nothing");

    // One paragraph alone, then all back to today's breaks.
    let (composers, _) = shown(&s.execute("type.setStyle", json!({"layer": made["layer"], "range": [0, 1], "everyLineComposer": false})).unwrap());
    assert_eq!(composers, [false, true, true], "the first paragraph alone changed");
    // The choice survives a PSD.
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    let reopened = photocraft_io::import("composer.psd", &psd).unwrap().document;
    let mut layers = reopened.layers.iter().filter_map(|l| if let photocraft_doc::LayerContent::Text(t) = &l.content { Some(t) } else { None });
    let mut end = 0;
    let runs = layers.next().unwrap().paragraph_runs().into_iter().map(|p| {
        end += p.len;
        (end, p.style.every_line_composer)
    });
    assert_eq!(per_paragraph(&runs.collect::<Vec<_>>()), [false, true, true], "after saving and opening");
    let (_, back) = shown(&s.execute("type.setStyle", json!({"everyLineComposer": false})).unwrap());
    assert_eq!(back, single);

    // New type and an edit take the choice too, and refuse a wrong value.
    let made = s.execute("type.create", json!({"box": [8, 8, 260, 280], "text": TEXT, "everyLineComposer": true})).unwrap();
    assert_eq!(shown(&s.execute("type.info", json!({"layer": made["layer"]})).unwrap()).0, [true; 3]);
    let edit = |every: Value| json!({"layer": made["layer"], "replace": {"start": 0, "end": 1, "text": "T"}, "paragraph": {"everyLineComposer": every}});
    s.execute("type.edit", edit(json!(false))).unwrap();
    assert_eq!(shown(&s.execute("type.info", json!({"layer": made["layer"]})).unwrap()).0, [false, true, true]);
    s.execute("type.edit", edit(json!("single"))).unwrap_err();
    s.execute("type.create", json!({"x": 8, "y": 40, "text": "One", "everyLineComposer": "single"})).unwrap_err();
}
