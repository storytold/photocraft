//! The header distinguishes a frame from the group used to hold its contents (#31363).

use craft::behavior::IconId;
use photocraft_doc::Layer;
use serde_json::json;

use super::kind_icon;

#[test]
fn a_frame_keeps_its_icon_with_or_without_content() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.new.frame", json!({"x": 4, "y": 4, "width": 32, "height": 32})).unwrap();
    let layers = &session.active().unwrap().doc.layers;
    let frame = layers.iter().find(|l| l.frame.is_some()).unwrap();
    assert_eq!(kind_icon(frame), IconId::new("frame_placeholder"));

    let image = layers.iter().find(|l| l.frame.is_none()).unwrap().clone();
    let mut group = Layer::group("Contents", vec![image]);
    assert_eq!(kind_icon(&group), IconId::new("folder"));
    group.frame.clone_from(&frame.frame);
    assert_eq!(kind_icon(&group), IconId::new("frame_placeholder"));
}
