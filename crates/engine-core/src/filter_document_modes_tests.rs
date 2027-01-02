//! #29593, #29824, #30240, #30255, #30719, #30822, #31313: a filter the reference application does not offer for
//! a kind of document is refused there with the reason, and so is Last Filter when it would repeat it.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// RGB documents by their depth, the others by their mode. Indexed Color takes no filter at all, which has tests of its own.
const KINDS: [&str; 6] = ["8-bit", "16-bit", "32-bit", "Grayscale", "CMYK", "Lab"];

/// Each filter with the kinds of documents that refuse it.
const REFUSED: [(&str, &[&str]); 7] = [
    ("filter.noise.dustAndScratches", &["32-bit"]),
    ("filter.noise.median", &["32-bit"]),
    ("filter.other.hsbHsl", &["32-bit", "Grayscale", "CMYK", "Lab"]),
    ("filter.render.lensFlare", &["Grayscale", "CMYK", "Lab"]),
    ("filter.stylize.extrude", &["16-bit", "32-bit", "Lab"]),
    ("filter.stylize.oilPaint", &["Grayscale", "CMYK", "Lab"]),
    ("filter.video.ntscColors", &["Grayscale", "CMYK", "Lab"]),
];

/// A small document that was 8-bit RGB when `filter` ran in it and is of `kind` now.
fn after(filter: &str, kind: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute(filter, json!({})).unwrap();
    let (command, params) = match kind {
        "8-bit" => return s,
        "16-bit" => ("image.mode.bits16", Value::Null),
        "32-bit" => ("image.mode.bits32", Value::Null),
        "Grayscale" => ("image.mode.grayscale", Value::Null),
        "CMYK" => ("image.mode.cmyk", Value::Null),
        _ => ("image.mode.lab", Value::Null),
    };
    s.execute(command, params).unwrap_or_else(|e| panic!("{kind}: {e}"));
    s
}

/// `command` is greyed and refused for a reason that names `kind`, and leaves the document and its history alone.
fn assert_refused(s: &mut Session, command: &str, kind: &str) {
    let st = s.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    assert!(!s.is_enabled(command), "{command} is greyed in {kind}");
    let error = s.execute(command, json!({})).unwrap_err().to_string();
    assert!(error.contains(kind), "{command} in {kind}: {error}");
    let st = s.active().unwrap();
    assert!(st.doc == doc && st.history.past_len() == steps, "{command} changed the {kind} document");
}

#[test]
fn each_filter_and_its_repeat_are_refused_where_they_are_not_offered() {
    for (filter, refused) in REFUSED {
        for kind in KINDS {
            let mut s = after(filter, kind);
            if refused.contains(&kind) {
                assert_refused(&mut s, filter, kind);
                assert_refused(&mut s, "filter.lastFilter", kind);
            } else {
                // The repeat runs the filter in this document, so one run shows both.
                assert!(s.is_enabled(filter), "{filter} is offered in {kind}");
                let steps = s.active().unwrap().history.past_len();
                s.execute("filter.lastFilter", json!({})).unwrap_or_else(|e| panic!("{filter} again in {kind}: {e}"));
                assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{filter} again in {kind} is a step");
            }
        }
    }
}

#[test]
fn a_smart_object_is_refused_too_and_the_way_back_to_rgb_is_open() {
    for (filter, refused) in REFUSED {
        let kind = refused[0];
        let mut s = after(filter, kind);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        assert_refused(&mut s, filter, kind);
        let mut s = after(filter, kind);
        // Another filter can still be repeated there.
        s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
        assert!(s.is_enabled("filter.lastFilter"), "{kind}");
        s.execute(if kind.ends_with("-bit") { "image.mode.bits8" } else { "image.mode.rgb" }, json!({})).unwrap();
        s.execute(filter, json!({})).unwrap_or_else(|e| panic!("{filter} after {kind}: {e}"));
    }
}

/// A smart filter that a document has from before keeps rendering there, also when it is switched off and on again.
#[test]
fn a_stored_smart_filter_still_renders() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.edit("line", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 0, 9, 16), &[0.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.noise.median", json!({"radius": 3})).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert!(!s.is_enabled("filter.noise.median"));
    let mut on_the_line = || {
        let pixel = s.execute("document.pixel", json!({"x": 8, "y": 8})).unwrap();
        s.execute("layer.smartFilter.setVisible", json!({"index": 0})).unwrap();
        pixel
    };
    let (filtered, off, again) = (on_the_line(), on_the_line(), on_the_line());
    assert_ne!(filtered, off, "Median takes the thin line away, {off}");
    assert_eq!(filtered, again);
}

/// Not measured: a targeted alpha channel takes the filter as before.
#[test]
fn an_alpha_channel_keeps_the_filter() {
    for filter in ["filter.noise.dustAndScratches", "filter.stylize.extrude"] {
        let mut s = after(filter, "32-bit");
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        s.execute(filter, json!({})).unwrap_or_else(|e| panic!("{filter}: {e}"));
    }
}
