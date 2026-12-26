//! #34065: with one colour channel of an RGB document selected the Magic Eraser is refused before it changes anything;
//! it used to fill that channel with the background colour.

use super::*;

/// A red pixel layer, with a green background colour.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "mode": mode, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#00ff80"})).unwrap();
    s
}

/// Followed from the Channels panel, and named in the params with the composite selected there.
#[test]
fn one_colour_channel_refuses_the_click_and_the_composite_erases() {
    let panel = [8, 16, 32].map(|depth| (depth, "red", json!({"x": 4, "y": 4})));
    let named = [8, 16, 32].map(|depth| (depth, "composite", json!({"x": 4, "y": 4, "target": {"colors": [1]}})));
    for (depth, panel, p) in panel.into_iter().chain(named) {
        let mut s = session("rgb", depth);
        s.execute("channel.target", json!({"channel": panel})).unwrap();
        let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let err = s.execute("paint.magicEraser", p.clone()).unwrap_err().to_string();
        assert_eq!(err, MAGIC_ERASER_MASK_ERROR, "{depth}-bit {p}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{depth}-bit {p}: nothing changed");
        assert_eq!(st.history.past_len(), steps, "{depth}-bit {p}: no History step");
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("paint.magicEraser", json!({"x": 4, "y": 4})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[3], 0.0, "{depth}-bit: erased to transparency");
    }
}

/// The click is refused before a floating selection drops.
#[test]
fn a_refused_click_leaves_a_floating_selection_floating() {
    let mut s = session("rgb", 8);
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3, "dy": 0})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let err = s.execute("paint.magicEraser", json!({"x": 4, "y": 4, "target": {"colors": [0]}})).unwrap_err().to_string();
    assert_eq!(err, MAGIC_ERASER_MASK_ERROR);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece still floats");
}

/// Not measured, so as before: a locked or generative layer answers with its own refusal, and a CMYK ink is filled.
#[test]
fn a_locked_or_generative_layer_and_a_cmyk_ink_keep_their_behaviour() {
    let one_channel = json!({"x": 4, "y": 4, "target": {"colors": [0]}});
    let mut generative = session("rgb", 8);
    generative
        .edit("Generative Fill", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let shown = layer.surface().unwrap().clone();
            layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("red", vec![shown])));
            Ok(())
        })
        .unwrap();
    let err = generative.execute("paint.magicEraser", one_channel.clone()).unwrap_err().to_string();
    assert_eq!(err, photocraft_engine_core::generative_cmds::PAINT_REFUSAL);

    let mut locked = session("rgb", 8);
    locked.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let err = locked.execute("paint.magicEraser", one_channel.clone()).unwrap_err().to_string();
    assert!(err.contains("is locked"), "{err}");

    let mut cmyk = session("cmyk", 8);
    let pixel = |s: &Session| {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(4, 4)
    };
    let before = pixel(&cmyk);
    cmyk.execute("paint.magicEraser", one_channel).unwrap();
    let after = pixel(&cmyk);
    assert_ne!(after[0], before[0], "the ink is filled");
    assert_eq!(after[1..], before[1..], "the other inks and the alpha stay");
}
