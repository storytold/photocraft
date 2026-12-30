use serde_json::json;

use super::layer_select_wrap_tests::session;

#[test]
fn wrapping_adds_only_the_opposite_row_and_stops_when_full() {
    let (mut s, [bg, red, top]) = session();
    let history = s.active().unwrap().history.entries();
    let size = s.tools.brush.size;
    for (cmd, start, end) in [("layer.addBelowToSelection", bg, top), ("layer.addAboveToSelection", top, bg)] {
        s.execute("layer.select", json!({"layer": start.0})).unwrap();
        s.execute(cmd, json!({})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.selected_layers(), [bg, top]);
        assert_eq!(st.active_layer, Some(end));

        s.execute(cmd, json!({})).unwrap();
        for extra in ["layer.addAboveToSelection", "layer.addBelowToSelection"] {
            let result = s.execute(extra, json!({})).unwrap();
            assert_eq!(result["layer"], red.0);
            let st = s.active().unwrap();
            assert_eq!(st.selected_layers(), [bg, red, top]);
            assert_eq!(st.active_layer, Some(red));
        }
        assert_eq!(s.active().unwrap().history.entries(), history);
        assert_eq!(s.tools.brush.size, size);
    }
}

#[test]
fn selected_children_of_a_collapsed_group_do_not_count_as_all_rows() {
    let (mut s, [bg, red, top]) = session();
    s.execute("layer.select", json!({"layers": [red.0, top.0]})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.select", json!({"layers": [red.0, top.0]})).unwrap();
    s.execute("layer.addAboveToSelection", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, Some(bg));
    assert_eq!(st.selected_layers(), [bg, red, top]);
}
