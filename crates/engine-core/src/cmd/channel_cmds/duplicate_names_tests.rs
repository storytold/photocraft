//! #29522: a channel copied into the same document without a name, or with an empty one, is called `<name> copy`,
//! then the lowest free of `<name> copy 2`, `<name> copy 3`, … A copy of a copy numbers from the first name. A layer
//! mask's copy is `<layer> Mask copy`, numbered the same way. A given name, and a copy into another document or a new
//! one, keep today's names.

use serde_json::{Value, json};

use crate::Session;

/// An RGB document with one alpha channel, "Alpha 1".
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect()
}

/// Duplicates `params` and returns the new channel's name.
fn duplicate(s: &mut Session, params: Value) -> String {
    let r = s.execute("channel.duplicate", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
    let i = r["channel"].as_u64().map_or_else(|| names(s).len() - 1, |i| i as usize);
    names(s)[i].clone()
}

fn index_of(s: &Session, name: &str) -> usize {
    names(s).iter().position(|n| n == name).unwrap_or_else(|| panic!("a channel {name}"))
}

#[test]
fn copies_are_numbered_from_the_first_name() {
    let mut s = session();
    assert_eq!(duplicate(&mut s, json!({"channel": 0})), "Alpha 1 copy");
    assert_eq!(duplicate(&mut s, json!({"channel": 0})), "Alpha 1 copy 2");
    let copy = index_of(&s, "Alpha 1 copy");
    assert_eq!(duplicate(&mut s, json!({"channel": copy})), "Alpha 1 copy 3", "a copy of the copy");
    let copy2 = index_of(&s, "Alpha 1 copy 2");
    assert_eq!(duplicate(&mut s, json!({"channel": copy2})), "Alpha 1 copy 4", "a copy of copy 2");
}

#[test]
fn the_lowest_free_name_is_taken() {
    let mut s = session();
    for _ in 0..4 {
        duplicate(&mut s, json!({"channel": 0}));
    }
    let third = index_of(&s, "Alpha 1 copy 3");
    s.execute("channel.delete", json!({"channel": third})).unwrap();
    assert_eq!(duplicate(&mut s, json!({"channel": 0})), "Alpha 1 copy 3", "the gap between copy 2 and copy 4");
    let first = index_of(&s, "Alpha 1 copy");
    s.execute("channel.delete", json!({"channel": first})).unwrap();
    assert_eq!(duplicate(&mut s, json!({"channel": 0})), "Alpha 1 copy", "copy 2 to copy 4 there, but no copy");
}

#[test]
fn an_empty_name_gives_the_default_name() {
    let mut s = session();
    duplicate(&mut s, json!({"channel": 0}));
    assert_eq!(duplicate(&mut s, json!({"channel": 0, "name": ""})), "Alpha 1 copy 2");
}

#[test]
fn colour_channels_and_a_layer_mask_are_named_and_numbered() {
    let mut s = session();
    assert_eq!(duplicate(&mut s, json!({"channel": "red"})), "Red copy");
    assert_eq!(duplicate(&mut s, json!({"channel": "red"})), "Red copy 2");
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert_eq!(duplicate(&mut s, json!({"channel": "mask"})), "Top Mask copy");
    assert_eq!(duplicate(&mut s, json!({"channel": "mask"})), "Top Mask copy 2");
}

#[test]
fn a_given_name_and_other_documents_keep_todays_names() {
    let mut s = session();
    duplicate(&mut s, json!({"channel": 0}));
    assert_eq!(duplicate(&mut s, json!({"channel": 0, "name": "Alpha 1 copy"})), "Alpha 1 copy", "a given name is kept");
    let r = s.execute("channel.duplicate", json!({"channel": 0, "document": "new"})).unwrap();
    let doc = r["document"].as_u64().unwrap() as usize;
    assert_eq!(s.documents()[doc].doc.name, "Alpha 1 copy", "a new document keeps today's name");
}

#[test]
fn a_layer_masks_copy_into_a_new_or_another_document_keeps_the_composite_name() {
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let r = s.execute("channel.duplicate", json!({"channel": "mask", "document": "new"})).unwrap();
    let doc = r["document"].as_u64().unwrap() as usize;
    assert_eq!(s.documents()[doc].doc.name, "RGB copy");
    s.set_active(0);
    s.execute("file.new", json!({"width": 20, "height": 10})).unwrap();
    s.set_active(0);
    let r = s.execute("channel.duplicate", json!({"channel": "mask", "document": 2})).unwrap();
    let di = r["document"].as_u64().unwrap() as usize;
    let ci = r["channel"].as_u64().unwrap() as usize;
    assert_eq!(s.documents()[di].doc.channels[ci].name, "RGB copy");
}

#[test]
fn an_explicit_destination_that_is_the_source_document_is_numbered() {
    let mut s = session();
    duplicate(&mut s, json!({"channel": 0}));
    assert_eq!(duplicate(&mut s, json!({"channel": 0, "document": 0})), "Alpha 1 copy 2", "the active document's index");
    assert_eq!(duplicate(&mut s, json!({"channel": 0, "document": 0, "name": ""})), "Alpha 1 copy 3", "an empty name");
    assert_eq!(duplicate(&mut s, json!({"channel": 0, "document": null})), "Alpha 1 copy 4", "a null document");
}
