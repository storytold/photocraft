use serde_json::json;

const TILES: &str = "filter.stylize.tiles";
const LAST: &str = "filter.lastFilter";

fn session(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16, "mode": mode, "depth": depth})).unwrap();
    s
}

#[test]
fn tiles_and_its_repeat_are_refused_in_rgb_16_and_32_bit_and_work_again_at_8() {
    for (depth, reason) in [(16, "not available in 16-bit documents"), (32, "not available in 32-bit documents")] {
        let mut s = session("rgb", 8);
        s.execute(TILES, json!({})).unwrap();
        s.execute(if depth == 16 { "image.mode.bits16" } else { "image.mode.bits32" }, json!({})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let past = s.active().unwrap().history.past_len();
        for id in [TILES, LAST] {
            assert!(!s.is_enabled(id), "{id} at {depth} bit");
            assert!(s.execute(id, json!({})).unwrap_err().to_string().contains(reason), "{id} at {depth} bit");
            assert_eq!(s.active().unwrap().doc, before);
            assert_eq!(s.active().unwrap().history.past_len(), past);
        }
        s.execute("image.mode.bits8", json!({})).unwrap();
        assert!(s.is_enabled(TILES) && s.is_enabled(LAST), "Tiles at 8 bit after {depth}");
        s.execute(LAST, json!({})).unwrap();
    }
}

#[test]
fn other_modes_and_other_repeats_stay_as_they_are() {
    for (mode, depth) in [("rgb", 8), ("gray", 8), ("gray", 16), ("gray", 32), ("cmyk", 8), ("lab", 8), ("lab", 16)] {
        assert!(session(mode, depth).is_enabled(TILES), "{mode} {depth}");
    }
    let mut s = session("rgb", 16);
    s.execute("filter.pixelate.facet", json!({})).unwrap();
    assert!(s.is_enabled(LAST), "Last Filter repeating another filter works as today");
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.is_enabled(TILES), "the Quick Mask keeps today's behaviour");
    assert!(!s.is_enabled_with(TILES, &json!({"target": "pixels"})));
}

/// A type layer in RGB 16 bit: Tiles and its repeat are refused for the depth, also with `rasterize`, which must not
/// rasterize the layer for a filter that is then refused. Nothing changes.
#[test]
fn a_type_layer_is_not_rasterized_for_a_refused_tiles() {
    let mut s = session("rgb", 8);
    s.execute(TILES, json!({})).unwrap();
    s.execute("image.mode.bits16", json!({})).unwrap();
    s.execute("type.create", json!({"text": "A", "x": 2, "y": 12})).unwrap();
    let (doc, past) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    for id in [TILES, LAST] {
        for params in [json!({}), json!({"rasterize": true})] {
            let err = s.execute(id, params.clone()).unwrap_err().to_string();
            assert!(err.contains("16-bit"), "{id} {params}: {err}");
            assert!(s.active().unwrap().doc == doc, "{id} {params}: the document is unchanged");
            assert_eq!(s.active().unwrap().history.past_len(), past, "{id} {params}: no history state");
        }
    }
}
