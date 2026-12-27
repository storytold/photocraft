//! #30233: Difference Clouds is not available in a Lab document, nor is a Last Filter that would repeat it.

use serde_json::{Value, json};

use crate::Session;

const CLOUDS: &str = "filter.render.clouds";
const DIFFERENCE: &str = "filter.render.differenceClouds";
const LAST: &str = "filter.lastFilter";
const REASON: &str = "not available in Lab mode";

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s
}

/// Greyed and refused with the reason, and the document and its history stay as they were.
fn refused(s: &mut Session, id: &str, params: Value) {
    let state = |s: &Session| {
        let st = s.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        (st.history.entries(), surface.read_region(st.doc.bounds()))
    };
    let before = state(s);
    assert_eq!(s.disabled_reason(id).as_deref(), Some(REASON), "{id}");
    let error = s.execute(id, params).unwrap_err().to_string();
    assert!(error.contains(REASON), "{id}: {error}");
    assert!(state(s) == before, "{id} changed the document");
}

#[test]
fn a_lab_document_refuses_difference_clouds_but_not_clouds() {
    for depth in [8, 16] {
        let mut s = session("lab", depth);
        refused(&mut s, DIFFERENCE, json!({"seed": 1}));
        s.execute(CLOUDS, json!({"seed": 1})).unwrap();
        assert!(s.is_enabled(LAST), "Last Filter repeats Clouds");
        s.execute(LAST, json!({})).unwrap();
    }
}

#[test]
fn last_filter_follows_the_filter_it_repeats_and_the_mode() {
    let mut s = session("rgb", 8);
    s.execute(DIFFERENCE, json!({"seed": 1})).unwrap();
    assert!(s.is_enabled(LAST));
    s.execute("image.mode.lab", json!({})).unwrap();
    refused(&mut s, LAST, json!({}));
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert!(s.is_enabled(DIFFERENCE) && s.is_enabled(LAST));
    s.execute(LAST, json!({})).unwrap();
}

/// Last Filter is redirected to Difference Clouds, which edits a shown smart filter mask (Last Filter itself doesn't
/// follow it): the menu admits the repeat as the dispatch does.
#[test]
fn last_filter_is_admitted_for_a_shown_smart_filter_mask() {
    let mut s = session("rgb", 8);
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    s.execute(DIFFERENCE, json!({"seed": 1})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| crate::smart_cmds::filter_mask_surface(doc, id).map(|_| ())).unwrap();
    s.execute("image.mode.lab", json!({})).unwrap();
    refused(&mut s, LAST, json!({}));
    s.execute("view.layerMask", json!({"mode": "gray", "mask": "filter"})).unwrap();
    assert_eq!(s.disabled_reason(LAST), None);
}

#[test]
fn a_targeted_layer_mask_and_the_other_modes_keep_it() {
    let mut s = session("lab", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(DIFFERENCE, json!({"seed": 1, "target": "mask"})).unwrap();
    for mode in ["rgb", "cmyk", "grayscale"] {
        let mut s = session(mode, 8);
        s.execute(DIFFERENCE, json!({"seed": 1})).unwrap_or_else(|e| panic!("{mode}: {e}"));
    }
}

/// Asking to rasterize first changes nothing and names the colour mode, also on a locked type layer (which would
/// otherwise give the lock error) and for Last Filter repeating Difference Clouds.
#[test]
fn rasterize_before_difference_clouds_in_lab_is_refused_for_the_mode_even_when_locked() {
    let mut rgb = session("rgb", 8);
    rgb.execute(DIFFERENCE, json!({"seed": 1})).unwrap();
    let mut s = session("lab", 8);
    s.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    for lock in [false, true] {
        if lock {
            s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
        }
        let (doc, past) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let journal = s.journal.len();
        let err = s.execute(DIFFERENCE, json!({"seed": 1, "rasterize": true})).expect_err("refused").to_string();
        assert!(err.contains(REASON), "locked {lock}: {err}");
        assert!(s.active().unwrap().doc == doc, "locked {lock}: the document is unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), past, "locked {lock}: no history state");
        assert_eq!(s.journal.len(), journal, "locked {lock}: no journal entry");
    }
    // Last Filter repeating Difference Clouds, from a session that ran it in RGB.
    rgb.execute("file.new", json!({"width": 24, "height": 16, "mode": "lab", "background": "white"})).unwrap();
    rgb.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    rgb.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let err = rgb.execute(LAST, json!({"rasterize": true})).expect_err("refused").to_string();
    assert!(err.contains(REASON), "{err}");
}

/// A type layer with a colour channel targeted: the reason names the colour mode, not a layer to rasterize first, also
/// when asking for the rasterize step, and the document stays as it was.
#[test]
fn a_type_layer_with_a_colour_channel_targeted_in_lab_is_refused_for_the_mode() {
    let mut s = session("lab", 8);
    s.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    for params in [json!({"seed": 1}), json!({"seed": 1, "target": {"color": 0}}), json!({"seed": 1, "target": {"color": 1}, "rasterize": true})] {
        let why = s.disabled_reason_with(DIFFERENCE, &params).expect("greyed");
        assert!(why.contains(REASON), "{params}: {why}");
        let err = s.execute(DIFFERENCE, params.clone()).expect_err("refused").to_string();
        assert!(err.contains(REASON), "{params}: {err}");
        assert!(s.active().unwrap().doc == doc, "{params}: the document is unchanged");
    }
}
