//! #30264: Solarize is refused in a Lab document, as in the reference, with a reason that names the colour mode, and so
//! is Last Filter when it would repeat Solarize there. Find Edges stays available in Lab, Solarize in RGB, Grayscale and
//! CMYK and again after converting to RGB, and a targeted alpha channel in Lab is filtered as before.

use serde_json::json;

use crate::Session;

const SOLARIZE: &str = "filter.stylize.solarize";

fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16, "mode": mode, "background": "white"})).unwrap();
    s
}

/// `id` is greyed and refused with a reason naming Lab, and the document and its history are unchanged.
fn refused_in_lab(s: &mut Session, id: &str) {
    assert!(!s.is_enabled(id), "{id} is greyed");
    let (doc, past) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let err = s.execute(id, json!({})).expect_err("refused").to_string();
    assert!(err.contains("Lab"), "{id}: {err}");
    assert!(s.active().unwrap().doc == doc, "{id}: the document is unchanged");
    assert_eq!(s.active().unwrap().history.past_len(), past, "{id}: no history state");
}

#[test]
fn solarize_is_refused_in_lab() {
    let mut s = session("lab");
    refused_in_lab(&mut s, SOLARIZE);
}

#[test]
fn last_filter_repeating_solarize_is_refused_in_lab() {
    let mut s = session("rgb");
    s.execute(SOLARIZE, json!({})).unwrap();
    s.execute("file.new", json!({"width": 24, "height": 16, "mode": "lab", "background": "white"})).unwrap();
    refused_in_lab(&mut s, "filter.lastFilter");
    // After another filter, Last Filter repeats that one as before.
    s.execute("filter.stylize.findEdges", json!({})).unwrap();
    assert!(s.is_enabled("filter.lastFilter"), "Last Filter repeats Find Edges");
    s.execute("filter.lastFilter", json!({})).unwrap();
}

#[test]
fn find_edges_stays_available_in_lab() {
    let s = session("lab");
    assert!(s.is_enabled("filter.stylize.findEdges"));
}

#[test]
fn solarize_stays_available_in_other_modes_and_after_converting_to_rgb() {
    for mode in ["rgb", "grayscale", "cmyk"] {
        let mut s = session(mode);
        assert!(s.is_enabled(SOLARIZE), "{mode}");
        s.execute(SOLARIZE, json!({})).unwrap_or_else(|e| panic!("{mode}: {e}"));
    }
    let mut s = session("lab");
    s.execute("image.mode.rgb", json!({"profile": "srgb"})).unwrap();
    assert!(s.is_enabled(SOLARIZE), "after converting to RGB");
}

#[test]
fn a_targeted_alpha_channel_in_lab_is_filtered_as_before() {
    let mut s = session("lab");
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    assert!(s.is_enabled(SOLARIZE), "an alpha channel is not the colour channels");
    s.execute(SOLARIZE, json!({})).unwrap();
}

/// A type layer with one colour channel targeted: the reason names the colour mode, not a layer to rasterize first, and
/// asking for the rasterize step leaves the type layer in place.
#[test]
fn a_type_layer_in_lab_is_refused_for_the_mode_not_the_layer() {
    let mut s = session("lab");
    s.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    for params in [json!({}), json!({"target": {"color": 0}}), json!({"rasterize": true})] {
        let why = s.disabled_reason_with(SOLARIZE, &params).expect("greyed");
        assert!(why.contains("Lab"), "{params}: {why}");
        let err = s.execute(SOLARIZE, params.clone()).expect_err("refused").to_string();
        assert!(err.contains("Lab"), "{params}: {err}");
        assert!(s.active().unwrap().doc == doc, "{params}: the document is unchanged");
    }
}

/// Asking to rasterize first changes nothing and names the colour mode, also on a locked type layer (which would
/// otherwise give the lock error) and for Last Filter repeating Solarize.
#[test]
fn rasterize_before_solarize_in_lab_is_refused_for_the_mode_even_when_locked() {
    let mut rgb = session("rgb");
    rgb.execute(SOLARIZE, json!({})).unwrap();
    let mut s = session("lab");
    s.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    for lock in [false, true] {
        if lock {
            s.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
        }
        let (doc, past) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let journal = s.journal.len();
        let err = s.execute(SOLARIZE, json!({"rasterize": true})).expect_err("refused").to_string();
        assert!(err.contains("Lab"), "locked {lock}: {err}");
        assert!(s.active().unwrap().doc == doc, "locked {lock}: the document is unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), past, "locked {lock}: no history state");
        assert_eq!(s.journal.len(), journal, "locked {lock}: no journal entry");
    }
    // Last Filter repeating Solarize, from a session that ran it in RGB.
    rgb.execute("file.new", json!({"width": 24, "height": 16, "mode": "lab", "background": "white"})).unwrap();
    rgb.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    rgb.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let err = rgb.execute("filter.lastFilter", json!({"rasterize": true})).expect_err("refused").to_string();
    assert!(err.contains("Lab"), "{err}");
}

/// Last Filter repeats Solarize on a shown filter mask, as Solarize itself runs on it, so it isn't greyed there.
#[test]
fn last_filter_repeats_solarize_on_a_shown_filter_mask_in_lab() {
    let mut s = session("lab");
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("setup", |doc, _| {
        crate::smart_cmds::filter_mask_surface(doc, id)?;
        crate::smart_cmds::refresh_after_filter_mask_edit(doc, id)
    })
    .unwrap();
    s.execute("view.layerMask", json!({"mode": "gray", "mask": "filter"})).unwrap();
    s.execute(SOLARIZE, json!({})).unwrap();
    assert!(s.is_enabled("filter.lastFilter"), "Last Filter runs on the shown filter mask");
    let past = s.active().unwrap().history.past_len();
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert!(s.active().unwrap().history.past_len() > past, "the repeat is its own step");
    assert!(!s.is_enabled_with("filter.lastFilter", &json!({"target": "layer"})), "the smart object's pixels stay refused");
}
