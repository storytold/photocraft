//! #24779: a Gradient Fill layer made with the default gradient (Foreground to Transparent) or
//! with toolbox colours records the colours it used, as the reference application does, so the
//! step saves, loads back and plays the same fill whatever the toolbox colours are then.

use super::*;

fn active_fill(s: &Session) -> photocraft_doc::Fill {
    let st = s.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        photocraft_doc::LayerContent::Fill(f) => f.clone(),
        c => panic!("not a fill layer: {}", c.kind_name()),
    }
}

#[test]
fn default_gradient_fill_steps_save_load_and_play_their_recorded_colours() {
    for params in [json!({}), json!({"angle": 45}), json!({"from": "#2050a0"}), json!({"to": "#00ff00"})] {
        let mut s = crate::session();
        s.execute("tools.setColors", json!({"foreground": "#cc3311", "background": "#1188ee"})).unwrap();
        s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
        s.execute("actions.record", json!({"name": "A"})).unwrap();
        s.execute("layer.newFillLayer.gradient", params.clone()).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let made = active_fill(&s);
        let saved = s.execute("actions.save", json!({"action": "A"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "{params}: {saved}");

        // Loaded back into a session with other toolbox colours, it plays the recorded fill.
        let mut t = crate::session();
        let loaded = t.execute("actions.load", json!({"data": saved["data"]})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "{params}: {loaded}");
        t.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
        t.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
        let played = t.execute("actions.play", json!({"action": "A"})).unwrap();
        assert!(played.get("failed").is_none(), "{params}: {played}");
        let (photocraft_doc::Fill::Gradient { stops: a, opacity_stops: ao, .. }, photocraft_doc::Fill::Gradient { stops: b, opacity_stops: bo, .. }) =
            (made, active_fill(&t))
        else {
            panic!("not gradients")
        };
        // No opacity stops is the same as fully opaque ones.
        let opaque = |o: Vec<(f32, f32)>| if o.is_empty() { vec![(0.0, 1.0), (1.0, 1.0)] } else { o };
        assert_eq!((a, opaque(ao)), (b, opaque(bo)), "{params}");
    }
}
