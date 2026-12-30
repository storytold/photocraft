//! #30497: the panel's Next and Previous go by the selected comp, and the comp they apply is the selected one afterwards.

use serde_json::json;

use super::{highlighted, select, step};
use crate::PhotocraftApp;

#[test]
fn the_applied_comp_is_selected_after_a_step() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let [a, b, c] = ["A", "B", "C"].map(|name| app.run("layerComp.new", json!({"name": name})).unwrap()["comp"].as_u64().unwrap() as u32);
    // C is the applied one, B the selected one: Next applies B. Then it goes on from there.
    select(&mut app, Some(b));
    for expected in [b, c, a] {
        step(&mut app, "layerComp.next");
        assert_eq!(app.session.active().unwrap().doc.last_applied_comp, Some(expected));
        assert_eq!((app.ui.layer_comp_selected, highlighted(&app)), (Some(expected), Some(expected)));
    }
}
