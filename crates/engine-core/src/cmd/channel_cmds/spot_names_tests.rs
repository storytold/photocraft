use serde_json::json;

#[test]
fn automatic_spot_names_follow_the_largest_number_and_keep_typed_names() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":4, "height":4})).unwrap();
    let mut create = |params| {
        let reply = s.execute("channel.newSpot", params).unwrap();
        let index = reply["channel"].as_u64().unwrap() as usize;
        s.active().unwrap().doc.channels[index].name.clone()
    };
    assert_eq!(create(json!({})), "Spot Color 1");
    assert_eq!(create(json!({})), "Spot Color 2");
    for name in ["Spot Color 9", "Spot Color 99x", "Red", "Ink", "Ink"] {
        assert_eq!(create(json!({"name":name})), name);
    }
    assert_eq!(create(json!({})), "Spot Color 10");
    assert_eq!(create(json!({"name":""})), "Spot Color 11");
    create(json!({"name":"Spot Color 999999999999999999999999999999"}));
    assert_eq!(create(json!({})), "Spot Color 1000000000000000000000000000000");
    create(json!({"name":format!("Spot Color {}", u128::MAX)}));
    let fallback = create(json!({}));
    assert!(fallback.starts_with("Spot Color "));
    assert_eq!(s.active().unwrap().doc.channels.iter().filter(|ch| ch.name == fallback).count(), 1);
}
