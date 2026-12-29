//! The name of a new blank video layer: "Layer N", counted as Layer > New > Layer does (#30669).

use serde_json::json;

use crate::Session;

const BLANK: &str = "layer.videoLayers.newBlankVideoLayer";

/// A document whose only layers are the Background and one layer per name.
fn document(names: &[&str]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    for name in names {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    s
}

/// Runs `command` and returns the name of the layer it made, which is the active one.
fn name_after(s: &mut Session, command: &str) -> String {
    s.execute(command, json!({})).unwrap();
    let state = s.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().name.clone()
}

#[test]
fn the_number_follows_the_plain_layers() {
    assert_eq!(name_after(&mut document(&[]), BLANK), "Layer 1");
    let mut s = document(&["Layer 1"]);
    assert_eq!(name_after(&mut s, BLANK), "Layer 2");
    assert_eq!(name_after(&mut s, "layer.new.layer"), "Layer 3", "a plain layer counts the video layer");
    assert_eq!(name_after(&mut s, BLANK), "Layer 4");
}

#[test]
fn both_new_layer_commands_suggest_the_same_name() {
    for names in [&["Layer 5"][..], &["Layer 1", "Layer 3"], &["Sky"], &["Video Layer 7"]] {
        let plain = name_after(&mut document(names), "layer.new.layer");
        let mut s = document(names);
        assert_eq!(name_after(&mut s, BLANK), plain, "{names:?}");
        let kept: Vec<&str> = s.active().unwrap().doc.layers.iter().skip(1).take(names.len()).map(|l| l.name.as_str()).collect();
        assert_eq!(kept, names, "existing layers keep their names");
    }
}
