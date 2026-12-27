//! #32099: Merge Channels takes only flat grayscale documents (a Background alone) of the active
//! document's size and bit depth; a layered document would lose its layers when the merge closes it.

use serde_json::{Value, json};

use crate::Session;

/// Opens a document named `name` with `extra` params (8x8 grayscale, 8 bit, white Background).
fn open(s: &mut Session, name: &str, extra: Value) -> usize {
    let mut p = json!({"name": name, "width": 8, "height": 8, "mode": "grayscale"});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    s.execute("file.new", p).unwrap();
    s.active_index().unwrap()
}

fn names(s: &Session, docs: &[usize]) -> Vec<String> {
    docs.iter().map(|&i| s.documents()[i].doc.name.clone()).collect()
}

/// Which open documents are offered next to a flat 8-bit grayscale one, as measured in the reference.
#[test]
fn merge_offers_flat_documents_of_the_active_size_and_depth() {
    let mut s = crate::session();
    let active = open(&mut s, "active", json!({}));
    open(&mut s, "plain", json!({}));
    open(&mut s, "300 ppi", json!({"resolution": 300}));
    open(&mut s, "alpha", json!({}));
    s.execute("channel.new", json!({"fill": "white"})).unwrap();
    open(&mut s, "wider", json!({"width": 9}));
    open(&mut s, "16 bit", json!({"depth": 16}));
    open(&mut s, "layered", json!({}));
    s.execute("layer.new.layer", json!({})).unwrap();
    open(&mut s, "one layer", json!({"background": "transparent"}));
    open(&mut s, "rgb", json!({"mode": "rgb"}));
    s.set_active(active);
    assert_eq!(names(&s, &super::mergeable(&s)), ["active", "plain", "300 ppi", "alpha"]);
    assert!(s.is_enabled("channel.merge"));
}

/// Three 16-bit documents merge with each other; the 8-bit one open next to them stays out.
#[test]
fn three_sixteen_bit_documents_merge_without_an_eight_bit_one() {
    let mut s = crate::session();
    open(&mut s, "8 bit", json!({}));
    let active = open(&mut s, "a", json!({"depth": 16}));
    open(&mut s, "b", json!({"depth": 16}));
    open(&mut s, "c", json!({"depth": 16}));
    s.set_active(active);
    assert_eq!(names(&s, &super::mergeable(&s)), ["a", "b", "c"]);
    s.execute("channel.merge", json!({"mode": "rgb"})).unwrap();
    assert_eq!(s.active().unwrap().doc.depth, photocraft_color::SampleType::U16);
    let result = s.active_index();
    let left: Vec<usize> = (0..s.documents().len()).filter(|i| Some(*i) != result).collect();
    assert_eq!(names(&s, &left), ["8 bit"], "the 8-bit document stays open");
}

/// The command is unavailable when the active document does not qualify, however many others do.
#[test]
fn merge_is_unavailable_when_the_active_document_does_not_qualify() {
    for (active, extra, layer) in
        [("layered", json!({}), true), ("one layer", json!({"background": "transparent"}), false), ("rgb", json!({"mode": "rgb"}), false)]
    {
        let mut s = crate::session();
        for name in ["a", "b", "c"] {
            open(&mut s, name, json!({}));
        }
        open(&mut s, active, extra);
        if layer {
            s.execute("layer.new.layer", json!({})).unwrap();
        }
        assert!(super::mergeable(&s).is_empty(), "{active}");
        let why = s.disabled_reason("channel.merge").unwrap_or_default();
        assert!(!why.is_empty(), "{active}: Merge Channels should be greyed");
        assert!(s.execute("channel.merge", json!({})).is_err(), "{active}: nothing to merge without params");
        assert_eq!(s.documents().len(), 4, "{active}: nothing closed");
    }
}

/// Explicit `documents` refuse a layered document or one of another depth, name it and close nothing.
#[test]
fn explicit_documents_refuse_layered_and_other_depth_documents() {
    for (odd, extra, layer) in [("layered", json!({}), true), ("one layer", json!({"background": "transparent"}), false), ("deep", json!({"depth": 16}), false)]
    {
        let mut s = crate::session();
        open(&mut s, "a", json!({}));
        open(&mut s, "b", json!({}));
        open(&mut s, odd, extra);
        if layer {
            s.execute("layer.new.layer", json!({})).unwrap();
        }
        let err = s.execute("channel.merge", json!({"mode": "rgb", "documents": [0, 1, 2]})).unwrap_err().to_string();
        assert!(err.contains(odd), "{odd}: the refusal names the document: {err}");
        assert_eq!(s.documents().len(), 3, "{odd}: nothing closed");
    }
}

/// Explicit `documents` are judged by themselves, as before: the active document need not be one.
#[test]
fn explicit_documents_merge_whatever_the_active_document() {
    let mut s = crate::session();
    for name in ["a", "b", "c"] {
        open(&mut s, name, json!({}));
    }
    open(&mut s, "rgb", json!({"mode": "rgb"}));
    s.execute("channel.merge", json!({"mode": "rgb", "documents": [0, 1, 2]})).unwrap();
    assert_eq!(s.documents().len(), 2, "the three sources closed; the RGB document stays");
}

/// `documents: null` is no list, to the precondition as to the command: one document is not enough
/// (two were before Multichannel took two, #32100).
#[test]
fn a_null_document_list_is_judged_like_an_omitted_one() {
    let mut s = crate::session();
    open(&mut s, "a", json!({}));
    assert!(!s.is_enabled_with("channel.merge", &json!({"documents": null})));
}

/// A refused merge leaves a floating selection on the active document floating, with no History step.
#[test]
fn a_refused_merge_keeps_the_floating_selection() {
    let mut s = crate::session();
    for name in ["a", "b", "c"] {
        open(&mut s, name, json!({}));
    }
    open(&mut s, "deep", json!({"depth": 16}));
    let active = open(&mut s, "unrelated", json!({"mode": "rgb"}));
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 3, "height": 3})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    let steps = s.documents()[active].history.past_len();
    s.execute("channel.merge", json!({"mode": "rgb", "documents": [0, 1, 3]})).unwrap_err();
    assert_eq!(s.documents().len(), 5, "nothing closed");
    assert!(crate::float_cmds::floating(&s.documents()[active]).is_some(), "still floating");
    assert_eq!(s.documents()[active].history.past_len(), steps, "no History step");
}

/// Too few qualifying documents: the greyed reason names every condition, not only the size, so a
/// 16-bit or layered companion is not taken for a match (review on #34303).
#[test]
fn the_greyed_reason_names_flat_and_bit_depth() {
    let mut s = crate::session();
    let active = open(&mut s, "active", json!({}));
    open(&mut s, "16 bit a", json!({"depth": 16}));
    open(&mut s, "16 bit b", json!({"depth": 16}));
    s.set_active(active);
    let why = s.disabled_reason("channel.merge").unwrap_or_default();
    assert_eq!(why, "Merge Channels needs at least two open flat grayscale documents of the same size and bit depth");
}
