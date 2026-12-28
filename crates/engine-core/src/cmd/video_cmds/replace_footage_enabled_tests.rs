use crate::EngineError;
use serde_json::json;

#[test]
fn replace_footage_requires_one_video_layer_before_reading_a_path() {
    const REPLACE: &str = "layer.videoLayers.replaceFootage";
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let pixel = s.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let video = s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].clone();
    assert!(s.is_enabled(REPLACE));
    for (first, active) in [(&pixel, &video), (&video, &pixel)] {
        s.execute("layer.select", json!({"layer":first})).unwrap();
        s.execute("layer.select", json!({"layer":active, "mode":"add"})).unwrap();
        assert_eq!(s.is_enabled("layer.videoLayers.interpretFootage"), active == &video);
        assert!(!s.is_enabled(REPLACE));
        let reason = (crate::commands::find(REPLACE).unwrap().enabled)(&s).unwrap_err();
        assert!(!reason.is_empty());
        let before = s.active().unwrap().history.past_len();
        assert_eq!(s.execute(REPLACE, json!({})).unwrap_err(), EngineError::Disabled(REPLACE.into(), reason));
        assert_eq!(s.active().unwrap().history.past_len(), before);
    }
    s.execute("layer.select", json!({"layer":video})).unwrap();
    assert!(s.is_enabled(REPLACE));
}
