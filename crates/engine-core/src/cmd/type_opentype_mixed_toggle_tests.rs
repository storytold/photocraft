use super::*;

#[test]
fn mixed_fractions_turn_on_then_off_in_one_step_each() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 60})).unwrap();
    let [a, b] = ["1/2", "3/4"].map(|text| {
        let r = s.execute("type.create", json!({"text": text, "x": 5, "y": 30, "size": 20})).unwrap();
        LayerId(r["layer"].as_u64().unwrap())
    });
    let cmd = "type.openType.fractions";
    for active in [a, b] {
        s.execute(cmd, json!({"layer": a.0, "on": true})).unwrap();
        let st = s.active_mut().unwrap();
        st.set_active_layer(Some(active));
        *st.selection_mut() = vec![a, b];
        for expected in [true, false] {
            let before = s.active().unwrap().history.past_len();
            s.execute(cmd, json!({})).unwrap();
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), before + 1);
            for id in [a, b] {
                let LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("expected type layer") };
                assert_eq!(feature_on_at(t, 0, "frac"), expected, "active {active:?}, target {id:?}");
            }
        }
    }
}
