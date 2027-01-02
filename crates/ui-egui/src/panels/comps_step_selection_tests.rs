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

/// With the applied comp selected, a recorded Next steps on from the comp that is applied when the action plays.
#[test]
fn a_recorded_step_from_the_applied_comp_names_no_comp() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let [a, b, c] = ["A", "B", "C"].map(|name| app.run("layerComp.new", json!({"name": name})).unwrap()["comp"].as_u64().unwrap() as u32);
    app.run("layerComp.apply", json!({"comp": a})).unwrap();
    select(&mut app, Some(a));
    app.run("actions.record", json!({"name": "Step"})).unwrap();
    step(&mut app, "layerComp.next");
    app.run("actions.stop", json!({})).unwrap();
    let steps = app.run("actions.get", json!({"action": "Step"})).unwrap()["steps"].clone();
    assert_eq!(steps.as_array().map(Vec::len), Some(1), "{steps}");
    // Played with B applied it goes to C, not back to a comp the recording had selected.
    app.run("layerComp.apply", json!({"comp": b})).unwrap();
    app.run(steps[0][0].as_str().unwrap(), steps[0][1].clone()).unwrap();
    assert_eq!(app.session.active().unwrap().doc.last_applied_comp, Some(c));
}
