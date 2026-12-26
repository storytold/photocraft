//! #30785: Filter > Liquify is greyed in RGB 32-bit and Indexed Color documents, with a reason, and
//! refused from automation with and without strokes. Indexed Color was already refused for every
//! filter by #28801 (`session/execute.rs`); its case is kept here so it stays pinned. RGB 8/16-bit, CMYK 8-bit, Lab 8-bit and
//! Grayscale 8-bit stay live, as in the reference application. Modes and depths it was not
//! measured in keep their behaviour.

use serde_json::json;

use crate::Session;

const LIQUIFY: &str = "filter.liquify";

fn doc(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn indexed() -> Session {
    let mut s = doc("rgb", 8);
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s
}

fn strokes() -> serde_json::Value {
    json!({"strokes": [{"tool": "forwardWarp", "size": 20, "points": [[20, 30], [40, 30]]}]})
}

fn assert_greyed_and_refused(name: &str, mut s: Session, word: &str) {
    assert!(!s.is_enabled(LIQUIFY), "{name}: menu entry enabled");
    for (what, params) in [("with strokes", strokes()), ("without strokes", json!({}))] {
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let e = s.execute(LIQUIFY, params).unwrap_err().to_string();
        assert!(e.contains(word), "{name} {what}: {e}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{name} {what}: document changed");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "{name} {what}");
    }
}

#[test]
fn rgb_32_bit_is_greyed_and_refused_with_a_reason_and_leaves_the_document() {
    assert_greyed_and_refused("RGB 32-bit", doc("rgb", 32), "32-bit");
}

#[test]
fn indexed_color_is_greyed_and_refused_with_a_reason_and_leaves_the_document() {
    assert_greyed_and_refused("Indexed", indexed(), "Indexed");
}

#[test]
fn converting_to_16_bit_makes_liquify_available_again() {
    let mut s = doc("rgb", 32);
    assert!(!s.is_enabled(LIQUIFY));
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert!(s.is_enabled(LIQUIFY));
    assert_eq!(s.execute(LIQUIFY, strokes()).unwrap()["changed"], true);
}

#[test]
fn measured_live_modes_stay_enabled_and_run() {
    for (name, mut s) in [
        ("RGB 8-bit", doc("rgb", 8)),
        ("RGB 16-bit", doc("rgb", 16)),
        ("CMYK 8-bit", doc("cmyk", 8)),
        ("Lab 8-bit", doc("lab", 8)),
        ("Gray 8-bit", doc("grayscale", 8)),
    ] {
        assert!(s.is_enabled(LIQUIFY), "{name}");
        s.execute(LIQUIFY, strokes()).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// Not measured in the reference application: today's behaviour is kept.
#[test]
fn unmeasured_modes_keep_their_behaviour() {
    for (name, s) in
        [("Gray 32-bit", doc("grayscale", 32)), ("CMYK 16-bit", doc("cmyk", 16)), ("Lab 16-bit", doc("lab", 16)), ("Gray 16-bit", doc("grayscale", 16))]
    {
        assert!(s.is_enabled(LIQUIFY), "{name}");
    }
}

/// Not measured: a targeted layer mask, alpha channel or Quick Mask in a 32-bit RGB document keeps
/// today's behaviour (the entry stays enabled and Liquify runs on the target).
#[test]
fn a_targeted_mask_or_channel_in_32_bit_rgb_keeps_its_behaviour() {
    let mut mask = doc("rgb", 32);
    mask.execute("layer.layerMask.revealAll", json!({})).unwrap();
    mask.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let mut alpha = doc("rgb", 32);
    alpha.execute("channel.new", json!({"name": "Alpha"})).unwrap();
    let mut quick = doc("rgb", 32);
    quick.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    for (name, mut s) in [("layer mask", mask), ("alpha channel", alpha), ("Quick Mask", quick)] {
        assert!(s.is_enabled(LIQUIFY), "{name}: menu entry");
        s.execute(LIQUIFY, strokes()).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// A call that edits the layer's pixels (naming them, or the filter mask, which Liquify doesn't
/// paint into) is judged on them even while the Channels panel targets a layer mask, an alpha
/// channel or the Quick Mask: the 32-bit RGB refusal applies, in the query and at admission.
#[test]
fn an_explicit_pixel_target_in_32_bit_rgb_is_refused_while_a_channel_is_targeted() {
    let mut mask = doc("rgb", 32);
    mask.execute("layer.layerMask.revealAll", json!({})).unwrap();
    mask.execute("channel.target", json!({"channel": "mask"})).unwrap();
    let mut alpha = doc("rgb", 32);
    alpha.execute("channel.new", json!({"name": "Alpha"})).unwrap();
    let mut quick = doc("rgb", 32);
    quick.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    for (name, mut s) in [("layer mask", mask), ("alpha channel", alpha), ("Quick Mask", quick)] {
        for target in ["pixels", "filterMask"] {
            let mut params = strokes();
            params["target"] = json!(target);
            assert!(!s.is_enabled_with(LIQUIFY, &params), "{name} {target}: query");
            assert!(s.disabled_reason_with(LIQUIFY, &params).is_some_and(|why| why.contains("32-bit")), "{name} {target}: reason");
            let before = s.active().unwrap().doc.clone();
            let steps = s.active().unwrap().history.past_len();
            let e = s.execute(LIQUIFY, params).unwrap_err().to_string();
            assert!(e.contains("32-bit"), "{name} {target}: {e}");
            assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{name} {target}: document changed");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{name} {target}");
        }
    }
}

/// With a smart object holding a Liquify filter and a plain layer in a 32-bit RGB document (both
/// filterable), the query and admission agree on the 32-bit refusal for a call that names either
/// one while the other is active, with no target or a `filterMask` one.
#[test]
fn the_query_and_admission_agree_for_a_named_layer_in_32_bit_rgb() {
    let mut s = smart_liquify_in_32_bit();
    let smart = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let plain = s.active().unwrap().active_layer.unwrap();
    // The plain layer is active and the call names the smart object, then the other way round.
    for (active, named, allowed) in [(plain, smart, true), (smart, plain, false)] {
        s.execute("layer.select", json!({"layer": active.0})).unwrap();
        for target in [None, Some("filterMask")] {
            let mut params = strokes();
            params["layer"] = json!(named.0);
            if let Some(target) = target {
                params["target"] = json!(target);
            }
            assert_eq!(s.is_enabled_with(LIQUIFY, &params), allowed, "query naming {} with {target:?}", named.0);
            assert_eq!(s.execute(LIQUIFY, params).is_ok(), allowed, "admission naming {} with {target:?}", named.0);
        }
    }
}

fn smart_liquify_in_32_bit() -> Session {
    let mut s = doc("rgb", 16);
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.ok_or(crate::EngineError::NoDocument)?).and_then(|l| l.surface_mut()).ok_or(crate::EngineError::NoDocument)?;
        for y in 10..50 {
            for x in 10..50 {
                let v = ((x / 4 + y / 4) % 2) as f32;
                surf.write_pixel(x, y, &[v, 1.0 - v, 0.5, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute(LIQUIFY, strokes()).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.depth, photocraft_doc::SampleType::F32);
    s
}

/// Not measured: a Liquify smart filter already in a document that is then 32-bit RGB. Editing
/// it goes through `layer.smartFilter.setParams`, not `filter.liquify`, and keeps working; the
/// entry stays enabled on a smart object that already holds a Liquify filter.
#[test]
fn a_liquify_smart_filter_already_in_a_32_bit_document_keeps_its_behaviour() {
    let mut s = smart_liquify_in_32_bit();
    let edit = json!({"strokes": [{"tool": "bloat", "size": 20, "points": [[30, 30], [30, 30]]}]});
    s.execute("layer.smartFilter.setParams", json!({"params": edit, "replace": true})).unwrap();
    assert!(s.is_enabled(LIQUIFY), "smart object holding a Liquify filter");
    // A plain pixel layer of the same 32-bit document is greyed.
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(!s.is_enabled(LIQUIFY), "plain layer in the same document");
}
