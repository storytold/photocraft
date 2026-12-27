use super::style_asl_cmds::*;
use crate::Session;
use serde_json::{Value, json};

const IMPORT: &str = "style.presets.importAsl";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// The bytes of an `.asl` with the built-in group "Text Effects", as base64.
fn asl(s: &mut Session) -> String {
    s.execute("style.presets.exportAsl", json!({"group": "Text Effects"})).unwrap()["data"].as_str().unwrap().to_string()
}

fn names(s: &Session, group: &str) -> Vec<String> {
    use crate::presets::PresetsExt;
    s.presets().styles.iter().find(|g| g.name == group).map(|g| g.items.iter().map(|i| i.name.clone()).collect()).unwrap_or_default()
}

fn group_names(s: &Session) -> Vec<String> {
    use crate::presets::PresetsExt;
    s.presets().styles.iter().map(|g| g.name.clone()).collect()
}

/// #30935: loading a styles file again adds a numbered group at the end and leaves the first one,
/// with the styles the user added to it, as it is.
#[test]
fn loading_a_styles_file_again_adds_a_numbered_group() {
    let mut s = session();
    let data = asl(&mut s);
    let r = s.execute(IMPORT, json!({"data": data, "group": "d"})).unwrap();
    assert_eq!(r["group"], "d");
    let count = r["count"].as_u64().unwrap() as usize;
    // The user adds a style to "d".
    let layer = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.layerStyle.blendingOptions", json!({"layer": layer.0, "opacity": 60})).unwrap();
    s.execute("style.presets.new", json!({"name": "Mine", "group": "d", "layer": layer.0})).unwrap();
    let first = names(&s, "d");
    assert_eq!(first.len(), count + 1);

    let r = s.execute(IMPORT, json!({"data": data, "group": "d"})).unwrap();
    assert_eq!(r["group"], "d 2");
    assert_eq!(r["count"].as_u64().unwrap() as usize, count, "all the file's styles come again");
    assert_eq!(names(&s, "d"), first, "the first group, with the user's style, is as it was");
    assert_eq!(names(&s, "d 2").len(), count);
    assert_eq!(group_names(&s).last().map(String::as_str), Some("d 2"), "at the end of the list");

    let r = s.execute(IMPORT, json!({"data": data, "group": "d"})).unwrap();
    assert_eq!(r["group"], "d 3");
}

/// `replace: true` still drops the group of the same name first.
#[test]
fn replace_true_still_replaces_the_group() {
    let mut s = session();
    let data = asl(&mut s);
    s.execute(IMPORT, json!({"data": data, "group": "d"})).unwrap();
    let groups = group_names(&s);
    let r = s.execute(IMPORT, json!({"data": data, "group": "d", "replace": true})).unwrap();
    assert_eq!(r["group"], "d");
    assert_eq!(group_names(&s), groups);
}

/// A file named like a built-in group never changes it, with or without `replace`.
#[test]
fn a_built_in_group_is_not_changed_by_a_file_of_its_name() {
    let mut s = session();
    let basics = names(&s, "Basics");
    let data = asl(&mut s);
    for (replace, expected) in [(None, "Basics 2"), (None, "Basics 3"), (Some(true), "Basics 2")] {
        let mut p = json!({"data": data, "group": "Basics"});
        if let Some(r) = replace {
            p["replace"] = Value::Bool(r);
        }
        assert_eq!(s.execute(IMPORT, p).unwrap()["group"], expected);
        assert_eq!(names(&s, "Basics"), basics);
    }
}

/// The parameter text says what happens without `replace`.
#[test]
fn the_parameter_text_names_the_default() {
    let spec = specs().into_iter().find(|c| c.id == IMPORT).unwrap();
    assert!(spec.params.contains("\"replace\":bool=false"), "{}", spec.params);
    assert!(spec.params.contains("<group> 2"), "{}", spec.params);
}
