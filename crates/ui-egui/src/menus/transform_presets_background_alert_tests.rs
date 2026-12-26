//! #28315: Edit › Transform's rotations and flips chosen with the Background among several selected layers show an
//! error alert and change nothing.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::menus::invoke;

/// A document with the Background and a layer A, both selected when `background`.
fn app(background: bool) -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.session.execute("shape.create", json!({"kind": "rect", "rect": [20, 30, 40, 40], "fill": "#ff0000"})).unwrap();
    if background {
        let bg = app.session.active().unwrap().doc.layers[0].id;
        app.session.execute("layer.select", json!({"layer": bg.0, "mode": "add"})).unwrap();
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// The fields of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<Value> {
    app.framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert")).filter_map(|d| d.fields).collect()
}

const ENTRIES: [(&str, &str); 5] = [
    ("edit.transform.rotate180", "Could not rotate because the layer is locked."),
    ("edit.transform.rotate90Cw", "Could not rotate because the layer is locked."),
    ("edit.transform.rotate90Ccw", "Could not rotate because the layer is locked."),
    ("edit.transform.flipHorizontal", "Could not flip because the layer is locked."),
    ("edit.transform.flipVertical", "Could not flip because the layer is locked."),
];

#[test]
fn each_entry_shows_its_alert_and_changes_nothing() {
    for (id, message) in ENTRIES {
        let (mut app, ctx) = app(true);
        let st = app.session.active().unwrap();
        let (doc, steps) = (st.doc.clone(), st.history.past_len());
        assert!(invoke(&mut app, &ctx, id, json!({})).is_err(), "{id} is refused");
        let open = alerts(&app);
        assert_eq!(open.len(), 1, "{id}: one alert");
        assert_eq!(open[0]["message"], message, "{id}");
        let st = app.session.active().unwrap();
        assert!(st.doc == doc && st.history.past_len() == steps, "{id}: nothing changed");
    }
}

#[test]
fn a_layer_alone_turns_without_an_alert() {
    for (id, _) in ENTRIES {
        let (mut app, ctx) = app(false);
        invoke(&mut app, &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(alerts(&app).is_empty(), "{id}");
    }
}
