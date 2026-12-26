//! #11932: a Color Replacement command without brush params paints with the 20 px default brush, not with the tool's
//! reset tip (13 px at 25 % spacing). The tips themselves are checked in `reset_tip_tests.rs`.

use serde_json::{Value, json};

/// The layer's pixels after a short Color Replacement stroke over red, with `extra` params.
fn replaced(extra: Value) -> Vec<f32> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    let mut p = json!({"points": [[20, 50], [80, 50]]});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("paint.colorReplacement", p).unwrap();
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
}

#[test]
fn commands_without_brush_params_keep_the_default_brush() {
    let default = replaced(json!({"brush": {"size": 20, "hardness": 1.0, "spacing": 0.1}}));
    assert!(replaced(json!({})) == default, "no brush params paint with the 20 px default");
    // The pixels tell Color Replacement's reset tip apart, so the comparison would catch it.
    assert!(replaced(json!({"brush": {"size": 13, "hardness": 1.0, "spacing": 0.25}})) != default);
}
