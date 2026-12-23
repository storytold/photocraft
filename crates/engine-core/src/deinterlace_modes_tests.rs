//! #28024: De-Interlace is refused in CMYK and Indexed Color documents.

use serde_json::{Value, json};

use crate::Session;

const DE_INTERLACE: &str = "filter.video.deInterlace";
const LAST_FILTER: &str = "filter.lastFilter";

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s
}

fn convert(s: &mut Session, id: &str) {
    let params = if id == "image.mode.indexedColor" { json!({"palette": "exact", "forced": "none", "dither": "none"}) } else { json!({}) };
    s.execute(id, params).unwrap();
}

fn assert_refused(s: &mut Session, id: &str, mode: &str) {
    let steps = s.active().unwrap().history.past_len();
    let journal = s.journal.len();
    assert!(!s.is_enabled(id), "{id} is greyed out in {mode}");
    let error = s.execute(id, json!({})).unwrap_err().to_string();
    assert!(error.contains(&format!("not available in {mode} mode")), "{id}: {error}");
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert_eq!(s.journal.len(), journal);
}

#[test]
fn cmyk_and_indexed_documents_refuse_de_interlace_and_its_repeat() {
    for (convert_id, mode) in [("image.mode.cmyk", "CMYK Color"), ("image.mode.indexedColor", "Indexed Color")] {
        let mut s = document();
        s.execute(DE_INTERLACE, Value::Null).unwrap();
        convert(&mut s, convert_id);
        assert_refused(&mut s, DE_INTERLACE, mode);
        assert_refused(&mut s, LAST_FILTER, mode);
        convert(&mut s, "image.mode.rgb");
        assert!(s.is_enabled(DE_INTERLACE));
        assert!(s.is_enabled(LAST_FILTER));
        s.execute(LAST_FILTER, json!({})).unwrap();
    }
}

#[test]
fn cmyk_keeps_other_repeats_and_de_interlace_on_a_mask_or_channel() {
    let mut s = document();
    s.execute("filter.blur.gaussianBlur", json!({})).unwrap();
    convert(&mut s, "image.mode.cmyk");
    assert!(s.is_enabled(LAST_FILTER));
    s.execute(LAST_FILTER, json!({})).unwrap();

    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute(DE_INTERLACE, json!({"target": "mask"})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s.execute(DE_INTERLACE, json!({"target": {"channel": 0}})).unwrap();
}
