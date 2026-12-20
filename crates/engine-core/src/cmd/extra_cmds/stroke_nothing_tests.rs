use super::*;

#[test]
fn stroke_without_a_selection_needs_nontransparent_pixels() {
    for hidden_color in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
        if hidden_color {
            s.edit("hidden color", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                surf.fill_rect(Rect::new(10, 10, 20, 20), &[1.0, 0.0, 0.0, 0.0]);
                assert!(!surf.content_bounds().is_empty(), "the layer stores hidden color");
                assert!(surf.covered_bounds().is_empty(), "the hidden color has no coverage");
                Ok(())
            })
            .unwrap();
        }
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        let journal = s.journal.len();
        let result = s.execute("edit.stroke", json!({"color": "#00ff00"}));
        assert!(matches!(result, Err(EngineError::Other(message)) if message.contains("nothing to stroke")), "an empty layer has no edge");
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), history);
        assert_eq!(s.journal.len(), journal);

        // A selection supplies its own edge even when the target layer is empty.
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
        s.execute("edit.stroke", json!({"color": "#00ff00"})).unwrap();
        let st = s.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!(surf.rgba(10, 15), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(surf.rgba(15, 15)[3], 0.0);
    }
}
