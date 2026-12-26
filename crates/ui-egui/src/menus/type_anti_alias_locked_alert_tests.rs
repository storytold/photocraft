//! #32315: Type › Anti-Alias on a single type layer under Lock All shows the Type tool's alert and changes nothing.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::menus::invoke;

/// Two type layers, the second one active with `lock` on it, and the first one selected too when `both`.
fn app(lock: Value, both: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 60, "height": 60})).unwrap();
    app.session.execute("type.create", json!({"x": 5, "y": 20, "text": "a", "size": 12})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("type.create", json!({"x": 5, "y": 50, "text": "b", "size": 12})).unwrap();
    app.session.execute("layer.lockLayers", lock).unwrap();
    if both {
        app.session.execute("layer.select", json!({"layer": other.0, "mode": "add"})).unwrap();
    }
    app.sync_views();
    app
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<Value> {
    let open = app.framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert"));
    open.filter_map(|d| d.fields).map(|fields| fields["message"].clone()).collect()
}

#[test]
fn only_a_single_layer_under_lock_all_gets_the_alert() {
    let all = json!({"all": true});
    for (lock, both, applies, alert) in [(all.clone(), false, false, true), (all, true, false, false), (json!({"position": true}), false, true, false)] {
        let mut app = app(lock.clone(), both);
        let st = app.session.active().unwrap();
        let (doc, steps) = (st.doc.clone(), st.history.past_len());
        let ctx = app.ctx().clone();
        let result = invoke(&mut app, &ctx, "type.antiAlias.none", json!({}));
        let case = format!("{lock}, both: {both}");
        assert_eq!(result.is_ok(), applies, "{case}: {result:?}");
        let expected: &[&str] = if alert { &["Could not use the type tool because the layer is locked."] } else { &[] };
        assert_eq!(alerts(&app), expected, "{case}");
        let st = app.session.active().unwrap();
        assert_eq!((st.doc == doc, st.history.past_len() == steps), (!applies, !applies), "{case}");
    }
}
