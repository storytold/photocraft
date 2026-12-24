use serde_json::json;

#[test]
fn emboss_refuses_an_empty_named_layer_without_recording_history() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let background = s.active().unwrap().active_layer.unwrap();
    let empty = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    let history = s.active().unwrap().history.past_len();
    let journal = s.journal.len();
    let err = s.execute("filter.stylize.emboss", json!({"layer": empty})).unwrap_err().to_string();
    assert!(err.contains("pixel layer is empty"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), history);
    assert_eq!(s.journal.len(), journal);
    assert!(s.execute("filter.stylize.emboss", json!({"layer": background.0})).is_ok());
}

#[test]
fn last_filter_refuses_empty_pixels_without_replacing_the_previous_filter() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("filter.stylize.emboss", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let history = s.active().unwrap().history.past_len();
    let previous = crate::filters::last_filter(&s);
    let err = s.execute("filter.lastFilter", json!({})).unwrap_err().to_string();
    assert!(err.contains("pixel layer is empty"), "{err}");
    assert_eq!(s.active().unwrap().history.past_len(), history);
    assert_eq!(crate::filters::last_filter(&s), previous);
}

#[test]
fn empty_emboss_keeps_a_floating_selection() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let history = s.active().unwrap().history.past_len();
    assert!(s.execute("filter.stylize.emboss", json!({})).is_err());
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn an_empty_layer_does_not_block_a_quick_mask_target() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(s.execute("filter.stylize.emboss", json!({})).is_ok());
}

#[test]
fn an_empty_layer_with_a_color_channel_target_keeps_its_existing_behavior() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.execute("filter.stylize.emboss", json!({"target": {"colors": [0]}})).is_ok());
    s.execute("channel.target", json!({"colors": [0]})).unwrap();
    assert!(s.execute("filter.stylize.emboss", json!({})).is_ok());
}
