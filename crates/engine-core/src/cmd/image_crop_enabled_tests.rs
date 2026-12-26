//! #30441: Image > Crop is greyed without a selection and enabled with one. A call that passes
//! an explicit rectangle (the Crop tool, actions, the command interface) still runs without a
//! selection. The state with an open Crop tool frame is *not measured* and keeps today's
//! behaviour (the shell decides it); so do other modes, depths and layer kinds, which the
//! tests below only pin as unchanged.

use serde_json::{Value, json};

use crate::{EngineError, Session};

const CMD: &str = "image.crop";

fn session(extra: Value) -> Session {
    let mut s = crate::session();
    let mut p = json!({"width": 40, "height": 30, "background": "white"});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    s.execute("file.new", p).unwrap();
    s
}

fn select(s: &mut Session) {
    s.execute("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 8})).unwrap();
}

fn size(s: &Session) -> (u32, u32) {
    let d = s.active().unwrap();
    (d.doc.size.width, d.doc.size.height)
}

#[test]
fn greyed_without_a_selection() {
    let s = session(json!({}));
    assert!(!s.is_enabled(CMD));
    assert!(s.disabled_reason(CMD).is_some());
    let spec = crate::commands::find(CMD).unwrap();
    assert!((spec.enabled)(&s).is_err());
}

#[test]
fn enabled_with_a_selection_and_crops_to_it() {
    let mut s = session(json!({}));
    select(&mut s);
    assert!(s.is_enabled(CMD));
    s.execute(CMD, json!({})).unwrap();
    assert_eq!(size(&s), (10, 8));
}

#[test]
fn greyed_again_once_the_selection_is_gone() {
    let mut s = session(json!({}));
    select(&mut s);
    s.execute("select.deselect", json!({})).unwrap();
    assert!(!s.is_enabled(CMD));
}

#[test]
fn no_selection_call_is_refused_without_changing_the_document() {
    let mut s = session(json!({}));
    let err = s.execute(CMD, json!({})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)) || err.to_string().contains("nothing to crop"), "{err:?}");
    assert_eq!(size(&s), (40, 30));
}

#[test]
fn no_document_stays_disabled() {
    let s = crate::session();
    assert!(!s.is_enabled(CMD));
}

/// Pass on both trees: an explicit rectangle needs no selection.
#[test]
fn explicit_rect_works_without_a_selection() {
    let mut s = session(json!({}));
    assert!(s.is_enabled_with(CMD, &json!({"x": 2, "y": 3, "width": 20, "height": 10})));
    s.execute(CMD, json!({"x": 2, "y": 3, "width": 20, "height": 10})).unwrap();
    assert_eq!(size(&s), (20, 10));
}

/// Pass on both trees: an incomplete rectangle is still refused (#9279), with or without a selection.
#[test]
fn incomplete_rect_is_still_refused() {
    let mut s = session(json!({}));
    assert!(s.execute(CMD, json!({"x": 2, "y": 3, "width": 20})).is_err());
    select(&mut s);
    assert!(s.execute(CMD, json!({"x": 2, "y": 3, "width": 20})).is_err());
    assert_eq!(size(&s), (40, 30));
}

/// Pass on both trees: the other colour modes and depths keep the same states.
#[test]
fn other_modes_and_depths_follow_the_selection_rule() {
    for extra in [json!({"mode": "gray"}), json!({"mode": "cmyk"}), json!({"depth": 16}), json!({"depth": 32})] {
        let mut s = session(extra.clone());
        select(&mut s);
        assert!(s.is_enabled(CMD), "{extra} with a selection");
        s.execute(CMD, json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        assert_eq!(size(&s), (10, 10), "{extra}");
    }
}
