use serde_json::json;

#[test]
fn unchanged_spot_options_keep_a_saved_document_clean() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8})).unwrap();
    s.execute("channel.new", json!({"name":"Ink"})).unwrap();
    let options = "channel.options";
    for params in [json!({"channel":0}), json!({"channel":0, "indicates":"spot", "color":"#ff0000", "solidity":40})] {
        let before = s.active().unwrap().history.past_len();
        s.execute(options, params).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.history.past_len(), before + 1);
        assert_eq!(d.history.undo_label(), Some("Channel Options"));
    }

    let d = s.active_mut().unwrap();
    d.saved_revision = d.revision;
    let history = d.history.entries();
    let plane = d.doc.channels[0].surface.clone();
    s.execute(options, json!({"channel":0, "name":"Ink", "indicates":"spot", "color":"#ff0000", "solidity":40})).unwrap();
    assert!(!s.active().unwrap().is_dirty(), "unchanged spot options marked the document dirty");
    assert_eq!(s.active().unwrap().history.entries(), history);

    for params in [json!({"channel":0, "name":"Varnish"}), json!({"channel":0, "color":"#00ff00"}), json!({"channel":0, "solidity":60})] {
        let before = s.active().unwrap().history.past_len();
        s.execute(options, params).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.history.past_len(), before + 1);
        assert_eq!(d.history.undo_label(), Some("Spot Channel Options"));
        assert_eq!(d.doc.channels[0].surface, plane);
    }
}
