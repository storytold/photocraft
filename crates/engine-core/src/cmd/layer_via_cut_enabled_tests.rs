use serde_json::json;

const CUT: &str = "layer.new.layerViaCut";

fn refused(s: &mut crate::Session) {
    let d = s.active().unwrap();
    let (doc, steps) = (d.doc.clone(), d.history.past_len());
    let reason = s.disabled_reason(CUT).unwrap();
    assert!(reason.contains("selection"), "{reason}");
    assert!(matches!(s.execute(CUT, json!({})), Err(crate::EngineError::Disabled(_, why)) if why == reason));
    let d = s.active().unwrap();
    assert_eq!(d.doc, doc);
    assert_eq!(d.history.past_len(), steps);
}

#[test]
fn selecting_layers_does_not_substitute_for_selecting_pixels_to_cut() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    refused(&mut s);
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    refused(&mut s);
    let first = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layerViaCopy", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
    refused(&mut s);
}
