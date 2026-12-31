//! Layer › Layer Mask on the Background turns it into "Layer 0" with the mask (#30511).

use serde_json::json;

use crate::PhotocraftApp;

fn app(selection: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    if selection {
        app.run("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
    }
    app
}

/// The Layer Mask entries the menu shows enabled, sorted, without the separators.
fn enabled(app: &PhotocraftApp) -> Vec<String> {
    let rows = crate::menus::menu_rows(app);
    let mut ids: Vec<String> =
        rows.into_iter().filter(|row| row.path == ["Layer", "Layer Mask"] && row.enabled && !row.command.id.is_empty()).map(|row| row.command.id).collect();
    ids.sort();
    ids
}

#[test]
fn the_background_takes_a_mask_from_the_menu() {
    let hide_all = "layer.layerMask.hideAll";
    let reveal_all = "layer.layerMask.revealAll";
    assert_eq!(enabled(&app(false)), [hide_all, reveal_all]);
    let all = [hide_all, "layer.layerMask.hideSelection", reveal_all, "layer.layerMask.revealSelection"];
    assert_eq!(enabled(&app(true)), all);
    for id in all {
        let mut app = app(true);
        let steps = app.session.active().unwrap().history.past_len();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!((st.history.past_len(), st.history.undo_label()), (steps + 1, Some("Add Layer Mask")), "{id}");
        assert!(st.doc.background().is_none(), "{id}");
        assert_eq!((st.doc.layers.len(), st.doc.layers[0].name.as_str(), st.doc.layers[0].mask.is_some()), (1, "Layer 0", true), "{id}");
        app.run("edit.undo", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.background().is_some_and(|b| b.mask.is_none()) && doc.selection.is_some(), "{id}: undone");
    }
}

#[test]
fn a_background_that_cannot_take_a_mask_greys_every_entry() {
    for (id, params) in [
        ("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})),
        ("layer.setProps", json!({"locks": {"all": true}})),
        ("select.editInQuickMaskMode", json!({"on": true})),
    ] {
        let mut app = app(true);
        app.run(id, params).unwrap();
        let st = app.session.active().unwrap();
        assert!(st.doc.background().is_some_and(|b| Some(b.id) == st.active_layer), "{id}: the Background is active");
        assert_eq!(enabled(&app), [""; 0], "{id}");
    }
}
