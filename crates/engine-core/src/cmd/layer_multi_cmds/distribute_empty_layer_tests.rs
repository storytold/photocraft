use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn two_endpoints_and_an_unbounded_layer_record_a_step_without_moving() {
    for extra in ["layer.new.layer", "layer.newAdjustmentLayer.levels"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 16})).unwrap();
        let [a, b, middle] = [2, 32, 9].map(|x| {
            s.execute("layer.new.layer", json!({})).unwrap();
            s.edit("paint", |doc, active| {
                let id = active.unwrap();
                doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(x, 2, x + 3, 6), &[1.0; 4]);
                Ok(id)
            })
            .unwrap()
        });
        s.execute(extra, json!({})).unwrap();
        let unbounded = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.select", json!({"layers":[a.0,b.0,unbounded.0]})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        let cmd = "layer.distribute.leftEdges";
        assert_eq!(s.execute(cmd, json!({})).unwrap()["moved"], 0);
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert!(s.active().unwrap().doc == before);

        s.execute("layer.select", json!({"layer":middle.0,"mode":"add"})).unwrap();
        assert_eq!(s.execute(cmd, json!({})).unwrap()["moved"], 1);
        s.execute("layer.select", json!({"layer":a.0})).unwrap();
        let group = s.execute("layer.groupLayers", json!({})).unwrap()["layer"].clone();
        s.execute("layer.select", json!({"layers":[group,a.0,b.0]})).unwrap();
        let before = s.active().unwrap().doc.clone();
        assert!(s.execute(cmd, json!({})).is_err());
        assert!(s.active().unwrap().doc == before);
    }
}
