use serde_json::{Value, json};

#[test]
fn filter_history_names_the_target_and_result_for_toggles_and_explicit_states() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let target = s.active().unwrap().active_layer.unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 24})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 2})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();

    let mut step = |command: &str, mut params: Value, label: &str| {
        params["layer"] = json!(target.0);
        let before = s.active().unwrap().history.past_len();
        s.execute(command, params).unwrap();
        let history = &s.active().unwrap().history;
        assert_eq!(history.past_len(), before + 1);
        assert_eq!(history.undo_label(), Some(label));
    };
    step("layer.smartFilter.disableSmartFilters", json!({}), "Disable All Smart Filters");
    step("layer.smartFilter.disableSmartFilters", json!({"enabled": true}), "Enable All Smart Filters");
    step("layer.smartFilter.disableFilterMask", json!({"enabled": false}), "Disable Filter Mask");
    step("layer.smartFilter.disableFilterMask", json!({}), "Enable Filter Mask");
    step("layer.smartFilter.setVisible", json!({"index": 0}), "Disable Filter Effect ( Offset )");
    step("layer.smartFilter.setVisible", json!({"index": 0, "visible": true}), "Enable Filter Effect ( Offset )");
    step("layer.smartFilter.setVisible", json!({}), "Disable Filter Effect ( Gaussian Blur )");
    step("layer.smartFilter.clearSmartFilters", json!({}), "Delete All Smart Filters");
}
