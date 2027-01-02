//! Invert, Desaturate and Equalize are greyed per document mode and depth as in the reference
//! application (#30388): Desaturate in Grayscale and Multichannel, Invert and Equalize in 32-bit
//! RGB, all three in 32-bit Grayscale. A targeted layer mask, alpha channel or Quick Mask keeps
//! today's behaviour.

use serde_json::{Value, json};

use crate::Session;

const INVERT: &str = "image.adjustments.invert";
const DESATURATE: &str = "image.adjustments.desaturate";
const EQUALIZE: &str = "image.adjustments.equalize";

fn document(mode: &str, depth: u64, convert: Option<(&str, Value)>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    if let Some((id, params)) = convert {
        s.execute(id, params).unwrap();
    }
    s
}

/// Each document and whether Invert, Desaturate and Equalize are enabled in it (the issue's table).
/// `None`: not checked here. Invert and Equalize on a Multichannel document's composite are refused
/// for another reason, a separate item of the same epic.
fn table() -> Vec<(&'static str, Session, [Option<bool>; 3])> {
    let indexed = ("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"}));
    vec![
        ("RGB 8", document("rgb", 8, None), [Some(true), Some(true), Some(true)]),
        ("RGB 16", document("rgb", 16, None), [Some(true), Some(true), Some(true)]),
        ("CMYK 8", document("cmyk", 8, None), [Some(true), Some(true), Some(true)]),
        ("CMYK 16", document("cmyk", 16, None), [Some(true), Some(true), Some(true)]),
        ("Lab 8", document("lab", 8, None), [Some(true), Some(true), Some(true)]),
        ("Lab 16", document("lab", 16, None), [Some(true), Some(true), Some(true)]),
        ("Indexed Color", document("rgb", 8, Some(indexed)), [Some(true), Some(true), Some(true)]),
        ("Grayscale 8", document("grayscale", 8, None), [Some(true), Some(false), Some(true)]),
        ("Grayscale 16", document("grayscale", 16, None), [Some(true), Some(false), Some(true)]),
        ("Multichannel", document("cmyk", 8, Some(("image.mode.multichannel", json!({})))), [None, Some(false), None]),
        ("RGB 32", document("rgb", 32, None), [Some(false), Some(true), Some(false)]),
        ("Grayscale 32", document("grayscale", 32, None), [Some(false), Some(false), Some(false)]),
        ("Bitmap", document("grayscale", 8, Some(("image.mode.bitmap", json!({"method": "threshold"})))), [Some(true), Some(false), Some(false)]),
    ]
}

#[test]
fn the_three_entries_follow_the_mode_and_depth_table() {
    for (name, mut s, expected) in table() {
        for (id, enabled) in [INVERT, DESATURATE, EQUALIZE].into_iter().zip(expected) {
            let Some(enabled) = enabled else { continue };
            assert_eq!(s.is_enabled(id), enabled, "{name}: {id} enabled; reason {:?}", s.disabled_reason(id));
            let (doc, steps) = s.active().map(|st| (st.doc.clone(), st.history.past_len())).unwrap();
            let result = s.execute(id, json!({}));
            if enabled {
                assert!(result.is_ok(), "{name}: {id} runs: {result:?}");
            } else {
                // The reason names the mode or depth that greys it, not some other refusal.
                let needle = if name == "Bitmap" {
                    "Bitmap mode"
                } else if id == DESATURATE && name.starts_with("Grayscale") {
                    "Grayscale mode"
                } else if id == DESATURATE && name == "Multichannel" {
                    "Multichannel mode"
                } else {
                    "32-bit"
                };
                assert!(
                    matches!(&result, Err(crate::EngineError::Disabled(_, why)) if why.contains(needle)),
                    "{name}: {id} is refused with a reason naming {needle:?}: {result:?}"
                );
                let after = s.active().unwrap();
                assert_eq!(after.doc, doc, "{name}: {id} changes nothing");
                assert_eq!(after.history.past_len(), steps, "{name}: {id} adds no history state");
            }
        }
    }
}

#[test]
fn a_targeted_colour_channel_does_not_enable_desaturate_in_multichannel() {
    let mut s = document("cmyk", 8, Some(("image.mode.multichannel", json!({}))));
    s.execute("channel.target", json!({"channel": {"color": 0}})).unwrap();
    assert!(!s.is_enabled(DESATURATE), "one channel targeted in the Channels panel");
    assert!(!s.is_enabled_with(DESATURATE, &json!({"target": {"color": 0}})), "one channel named in the call");
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute(DESATURATE, json!({})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}

#[test]
fn desaturate_in_rgb_32_bit_still_desaturates() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "mode": "rgb", "depth": 32, "background": "backgroundColor", "backgroundColor": [0.8, 0.2, 0.1]}))
        .unwrap();
    s.execute(DESATURATE, json!({})).unwrap();
    let px = photocraft_compose::flatten(&s.active().unwrap().doc).into_px()[0];
    assert!((px[0] - px[1]).abs() < 1e-4 && (px[1] - px[2]).abs() < 1e-4, "grey: {px:?}");
}

/// A layer mask, an alpha channel or the Quick Mask targeted in a refused document keeps today's
/// behaviour: the three commands edit it.
#[test]
fn masks_and_channels_keep_todays_behaviour_in_refused_documents() {
    for (mode, depth) in [("grayscale", 32), ("rgb", 32), ("grayscale", 8)] {
        let mut s = document(mode, depth, None);
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
        for target in [json!("mask"), json!({"channel": 0})] {
            for id in [INVERT, DESATURATE, EQUALIZE] {
                let p = json!({ "target": target });
                // The Channels panel targets the pixels: the call's own target decides.
                s.execute("channel.target", json!({"channel": "composite"})).unwrap();
                // Desaturate takes no layer mask (`edits_mask` lists what does); that is not this change.
                if id == DESATURATE && target == json!("mask") {
                    continue;
                }
                assert!(s.is_enabled_with(id, &p), "{mode} {depth}: {id} on {target}: {:?}", s.disabled_reason_with(id, &p));
                s.execute(id, p).unwrap_or_else(|e| panic!("{mode} {depth}: {id} on {target}: {e}"));
            }
        }
        // In Quick Mask mode the menu targets the Quick Mask (Desaturate's params cannot name it).
        s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        for id in [INVERT, DESATURATE, EQUALIZE] {
            assert!(s.is_enabled(id), "{mode} {depth}: {id} on the Quick Mask: {:?}", s.disabled_reason(id));
            s.execute(id, json!({})).unwrap_or_else(|e| panic!("{mode} {depth}: {id} on the Quick Mask: {e}"));
        }
    }
}

#[test]
fn a_targeted_ink_does_not_enable_desaturate_in_multichannel() {
    for depth in [8, 16] {
        let mut s = document("cmyk", depth, Some(("image.mode.multichannel", json!({}))));
        assert!(!s.active().unwrap().doc.channels.is_empty(), "premise: the inks are spot channels");
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        assert!(!s.is_enabled(DESATURATE), "{depth}-bit: one ink targeted in the Channels panel");
        assert!(!s.is_enabled_with(DESATURATE, &json!({"target": {"channel": 0}})), "{depth}-bit: one ink named in the call");
        let (doc, steps) = s.active().map(|st| (st.doc.clone(), st.history.past_len())).unwrap();
        assert!(s.execute(DESATURATE, json!({})).is_err(), "{depth}-bit");
        assert!(s.execute(DESATURATE, json!({"target": {"channel": 0}})).is_err(), "{depth}-bit");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{depth}-bit");
        assert_eq!(s.active().unwrap().doc, doc, "{depth}-bit: the inks and the composite are unchanged");
    }
}

/// A call naming a layer id the document does not have is not refused as "no active layer": the
/// precondition checks the active layer, as before, and the run reports the missing layer.
#[test]
fn a_missing_layer_id_is_not_reported_as_no_active_layer() {
    for id in [DESATURATE, EQUALIZE] {
        let mut s = document("rgb", 8, None);
        let p = json!({"layer": 999});
        if let Some(why) = s.disabled_reason_with(id, &p) {
            assert!(!why.contains("no active layer"), "{id}: {why}");
        }
        let steps = s.active().unwrap().history.past_len();
        let err = s.execute(id, p).expect_err("no layer 999").to_string();
        assert!(!err.contains("no active layer"), "{id}: {err}");
        assert!(err.contains("999"), "{id}: the error names the missing layer: {err}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{id}");
    }
}
