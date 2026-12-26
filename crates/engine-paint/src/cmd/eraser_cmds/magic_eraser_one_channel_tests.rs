//! #34065: with one colour channel of an RGB document selected the Magic Eraser is refused before it changes anything;
//! it used to fill that channel with the background colour.

use super::*;

#[test]
fn one_colour_channel_refuses_the_click_and_the_composite_erases() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#00ff80"})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    // Followed from the Channels panel, and named in the params.
    for p in [json!({"x": 4, "y": 4}), json!({"x": 4, "y": 4, "target": {"colors": [1]}})] {
        let err = s.execute("paint.magicEraser", p.clone()).unwrap_err().to_string();
        assert_eq!(err, MAGIC_ERASER_COMPOSITE_ERROR, "{p}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{p}: nothing changed");
        assert_eq!(st.history.past_len(), steps, "{p}: no History step");
    }
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("paint.magicEraser", json!({"x": 4, "y": 4})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(4, 4)[3], 0.0, "erased to transparency");
}
