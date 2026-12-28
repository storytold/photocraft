use serde_json::json;

use super::{Rect64, layer_bounds};

#[test]
fn fit_layers_uses_the_selected_boards_and_their_union() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 1200, "height": 800})).unwrap();
    let original = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.artboard", json!({"rect": [100, 100, 400, 300]})).unwrap();
    let a = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.artboard", json!({"rect": [700, 200, 200, 500]})).unwrap();
    let state = s.active().unwrap();
    let b = state.active_layer.unwrap();
    let fit = |id, selected: &[_]| layer_bounds(&state.doc, Some(id), selected);
    assert_eq!(fit(a, &[]), Rect64::new(100.0, 100.0, 500.0, 400.0));
    assert_eq!(fit(b, &[]), Rect64::new(700.0, 200.0, 900.0, 700.0));
    assert_eq!(fit(b, &[b, a]), Rect64::new(100.0, 100.0, 900.0, 700.0));
    assert_eq!(fit(a, &[a, original]), fit(original, &[]));
}
