//! #30758: explicit Lock Layers settings leave the Background intact.

use serde_json::json;

#[test]
fn confirming_the_group_settings_keeps_the_selected_background() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.background().unwrap();
    let (id, locks) = (bg.id, bg.locks);
    s.execute("layer.new.group", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    for all in [false, true] {
        s.execute("layer.lockLayers", json!({"transparency": false, "pixels": false, "position": false, "artboard": false, "all": all})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.background().map(|layer| (layer.id, layer.locks)), Some((id, locks)));
        assert_eq!(doc.layer(group).unwrap().locks.all, all);
    }
}

#[test]
fn explicit_locks_leave_the_background_and_record_one_step() {
    for with_pixel_layer in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        let bg = s.active().unwrap().doc.background().unwrap();
        let (id, locks) = (bg.id, bg.locks);
        let pixel = with_pixel_layer.then(|| {
            s.execute("layer.new.layer", json!({})).unwrap();
            let layer = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
            layer
        });
        for settings in
            [json!({"transparency": false, "pixels": false, "position": false, "artboard": false, "all": true}), json!({"pixels": true, "all": false})]
        {
            let before = s.active().unwrap().history.past_len();
            s.execute("layer.lockLayers", settings.clone()).unwrap();
            let st = s.active().unwrap();
            assert_eq!(st.doc.background().map(|l| (l.id, l.locks)), Some((id, locks)), "{settings}");
            assert_eq!(st.history.past_len(), before + 1);
            assert_eq!(st.history.undo_label(), Some("Lock Layers"));
            if let Some(pixel) = pixel {
                let after = st.doc.layer(pixel).unwrap().locks;
                assert_eq!(after.all, settings["all"]);
                // The dialog's All stores every lock with it (#30767).
                assert_eq!(after.pixels, settings["pixels"] == json!(true) || settings["all"] == json!(true));
            }
        }
    }
}
