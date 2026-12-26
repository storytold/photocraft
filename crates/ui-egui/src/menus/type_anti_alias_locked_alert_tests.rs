//! #32315: Type › Anti-Alias on a single type layer under Lock All shows the Type tool's alert and changes nothing.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::menus::invoke;

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<Value> {
    let open = app.framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert"));
    open.filter_map(|d| d.fields).map(|fields| fields["message"].clone()).collect()
}

fn active(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

#[test]
fn only_a_single_layer_under_its_own_lock_all_gets_the_alert() {
    for (case, applies, alert) in
        [("locked", false, true), ("locked, pixel layer selected too", false, false), ("group locked", false, false), ("position", true, false)]
    {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let mut run = |id: &str, params: Value| {
            app.run(id, params).unwrap_or_else(|e| panic!("{case}: {id}: {e}"));
            active(&app)
        };
        run("file.new", json!({"width": 60, "height": 60}));
        let pixels = run("layer.new.layer", json!({}));
        let text = run("type.create", json!({"x": 5, "y": 50, "text": "b", "size": 12}));
        if case == "group locked" {
            assert_ne!(run("layer.groupLayers", json!({})), text, "the group is active");
        }
        run("layer.lockLayers", if case == "position" { json!({"position": true}) } else { json!({"all": true}) });
        run("layer.select", json!({"layer": text}));
        if case == "locked, pixel layer selected too" {
            run("layer.select", json!({"layer": pixels, "mode": "add"}));
        }

        let st = app.session.active().unwrap();
        let (doc, steps) = (st.doc.clone(), st.history.past_len());
        let ctx = app.ctx().clone();
        let result = invoke(&mut app, &ctx, "type.antiAlias.none", json!({}));
        assert_eq!(result.is_ok(), applies, "{case}: {result:?}");
        let expected: &[&str] = if alert { &["Could not use the type tool because the layer is locked."] } else { &[] };
        assert_eq!(alerts(&app), expected, "{case}");
        let st = app.session.active().unwrap();
        assert_eq!((st.doc == doc, st.history.past_len() == steps), (!applies, !applies), "{case}");
    }
}
