use super::{HistScope, HistSource, IMAGE, ToneSpace, compute_histograms};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn selected_layer_counts_only_content_inside_the_selection() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    s.edit("Red square", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        layer.fill_rect(Rect::new(50, 25, 100, 75), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let st = s.active().unwrap();
    let layer = HistSource::Layer(st.active_layer.unwrap());
    let red = compute_histograms(&st.doc, layer, ToneSpace::Rgb, HistScope::Selection);
    let whole = compute_histograms(&st.doc, layer, ToneSpace::Rgb, HistScope::WholeInput);
    assert_eq!(red.pixel_count, 2500);
    assert_eq!(red.ch[1][255], 2500);
    assert_eq!(red.ch, whole.ch);
    assert_eq!(whole.pixel_count, 20000);
    assert_eq!(compute_histograms(&st.doc, IMAGE, ToneSpace::Rgb, HistScope::Selection).pixel_count, 20000);

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 75, "height": 100})).unwrap();
    let doc = &s.active().unwrap().doc;
    let selected = compute_histograms(doc, layer, ToneSpace::Rgb, HistScope::Selection);
    assert_eq!(selected.pixel_count, 1250);
    assert_eq!(selected.ch[1][255], 1250);
    assert_eq!(compute_histograms(doc, IMAGE, ToneSpace::Rgb, HistScope::Selection).pixel_count, 7500);
}
