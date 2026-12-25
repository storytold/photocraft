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

/// A drop that loses its piece, as when its tiles can't be allocated, leaves the layer empty only after it: the refusal
/// takes the drop back. A piece cut from an erased copy of the layer stands in for that failure.
#[test]
fn a_refusal_after_the_drop_puts_the_floating_piece_back() {
    for start_job in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":16, "height":16, "background":"transparent"})).unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            let canvas = doc.bounds();
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(canvas, &[0.8, 0.2, 0.1, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.float", json!({"dx":4})).unwrap();
        let mut erased = (*s.active().unwrap().doc).clone();
        let canvas = erased.bounds();
        erased.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(canvas, &[0.0; 4]);
        let lost = crate::float_cmds::CutParts::new(&erased, layer, false, [1.0; 4], false).unwrap();
        s.active_mut().unwrap().floating.as_mut().unwrap().parts = std::sync::Arc::new(crate::float_cmds::FloatingParts::Layer(std::sync::Arc::new(lost)));

        let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let err = if start_job { s.start(REDUCE, json!({})).err() } else { s.execute(REDUCE, json!({})).err() }.expect("the layer is empty");
        assert!(err.to_string().contains("selected area is empty"), "{err}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
        assert!(st.doc == doc && st.history.past_len() == steps, "nothing changed");
    }
}
