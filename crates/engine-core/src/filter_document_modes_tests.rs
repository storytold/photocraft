//! #29593, #29824, #30240, #30255, #30719, #30822, #31313: a filter the reference application does not offer for
//! a kind of document is refused there with the reason, and so is Last Filter when it would repeat it.

use serde_json::{Value, json};

use crate::Session;

/// RGB documents by their depth, the others by their mode.
const KINDS: [&str; 7] = ["8-bit", "16-bit", "32-bit", "Grayscale", "CMYK", "Lab", "Indexed Color"];

/// Each filter with the kinds of documents that refuse it.
const REFUSED: [(&str, &[&str]); 7] = [
    ("filter.noise.dustAndScratches", &["32-bit", "Indexed Color"]),
    ("filter.noise.median", &["32-bit", "Indexed Color"]),
    ("filter.other.hsbHsl", &["32-bit", "Grayscale", "CMYK", "Lab"]),
    ("filter.render.lensFlare", &["Grayscale", "CMYK", "Lab", "Indexed Color"]),
    ("filter.stylize.extrude", &["16-bit", "32-bit", "Lab", "Indexed Color"]),
    ("filter.stylize.oilPaint", &["Grayscale", "CMYK", "Lab", "Indexed Color"]),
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
        "Lab" => ("image.mode.lab", Value::Null),
        _ => ("image.mode.indexedColor", json!({"palette": "web"})),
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
                for command in [filter, "filter.lastFilter"] {
                    s.execute(command, json!({})).unwrap_or_else(|e| panic!("{command} after {filter} in {kind}: {e}"));
                }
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
