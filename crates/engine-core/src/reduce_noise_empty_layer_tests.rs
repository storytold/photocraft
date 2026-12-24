use serde_json::json;

const REDUCE: &str = "filter.noise.reduceNoise";

#[test]
fn empty_pixel_target_preserves_history_and_last_filter() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":16, "height":16, "background":"white"})).unwrap();
    let filled = s.active().unwrap().active_layer.unwrap();
    s.execute("filter.pixelate.mosaic", json!({"cellSize":4})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let empty = s.active().unwrap().active_layer.unwrap();
    let refused = |s: &mut crate::Session, cmd, params| {
        let doc = s.active().unwrap().doc.clone();
        let before = s.active().unwrap().history.past_len();
        let journal = s.journal.clone();
        let err = s.execute(cmd, params).unwrap_err();
        assert!(err.to_string().contains("selected area is empty"), "{err}");
        assert_eq!(s.journal, journal);
        assert_eq!(s.active().unwrap().history.past_len(), before);
        assert!(s.active().unwrap().doc == doc);
    };
    refused(&mut s, REDUCE, json!({}));
    s.execute(REDUCE, json!({"layer":filled.0})).unwrap();
    s.execute("layer.select", json!({"layer":filled.0})).unwrap();
    refused(&mut s, REDUCE, json!({"layer":empty.0}));
    s.execute(REDUCE, json!({})).unwrap();
    s.execute("layer.select", json!({"layer":empty.0})).unwrap();
    refused(&mut s, "filter.lastFilter", json!({}));

    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target.layerMask", json!({})).unwrap();
    s.execute(REDUCE, json!({})).unwrap();
}
