//! #30315, #31611, #32291: Render's Flame, Picture Frame and Tree on a type layer say that the layer must be rasterized,
//! instead of drawing on a new layer above the text.

use photocraft_engine::render_cmds::TYPE_LAYER;
use serde_json::json;

use crate::PhotocraftApp;

const DRAWINGS: [(&str, &str); 3] = [("filter.render.flame", "Flame"), ("filter.render.pictureFrame", "Picture Frame"), ("filter.render.tree", "Tree")];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.run("type.create", json!({"text": "Hello", "x": 10, "y": 40})).unwrap();
    app.sync_views();
    app
}

/// The layers and the history steps.
fn state(app: &PhotocraftApp) -> (usize, usize) {
    let st = app.session.active().unwrap();
    (st.doc.layers.len(), st.history.entries().len())
}

/// The text of each open dialog that is a message.
fn messages(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn choose(app: &mut PhotocraftApp, id: &str) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({}))
}

#[test]
fn a_type_layer_gets_a_message_instead_of_the_dialog() {
    for (id, name) in DRAWINGS {
        let mut app = app();
        assert!(crate::menus::is_enabled(&app, id), "{id} stays live");
        let before = state(&app);
        assert_eq!(choose(&mut app, id), Err(TYPE_LAYER.into()), "{id}: automation gets the engine's reason");
        let shown = messages(&app);
        assert_eq!((app.framework.dialogs.open_dialogs().len(), shown.len()), (1, 1), "{id}: only the message opens");
        assert!(shown[0].contains(name) && shown[0].contains("Rasterize"), "{id}: {}", shown[0]);
        assert_eq!(state(&app), before, "{id}: no layer and no step");
        assert_eq!(crate::app::translated_refusal(TYPE_LAYER).as_deref(), Some(TYPE_LAYER), "the status bar has a text for it");
    }
}

#[test]
fn after_rasterizing_the_dialog_opens_and_draws_on_the_layer() {
    for (id, _) in DRAWINGS {
        let mut app = app();
        app.run("layer.rasterize.type", json!({})).unwrap();
        let layers = state(&app).0;
        choose(&mut app, id).unwrap();
        assert!(messages(&app).is_empty(), "{id}");
        let dialog = app.framework.dialogs.open_dialogs().pop().expect("the filter's dialog").id;
        crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
        assert_eq!(state(&app).0, layers, "{id} draws on the layer itself");
    }
}

/// The editor of a recorded step is about the layer that the step draws on, and keeps the new layer it asks for.
#[test]
fn a_recorded_step_is_judged_on_its_own_layer() {
    for (id, _) in DRAWINGS {
        let mut app = app();
        let text = app.session.active().unwrap().active_layer.unwrap();
        let paper = app.session.active().unwrap().doc.layers[0].id;
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.ui.mask_target = false;
        let mask = json!({"layer": text.0, "target": "mask"});
        let steps = [(json!({}), false), (json!({"layer": text.0}), false), (json!({"newLayer": true}), true), (json!({"layer": paper.0}), true), (mask, true)];
        for (step, opens) in steps {
            let editor = crate::panels::actions::open_recorded_editor(&mut app, id, &step);
            assert_eq!(editor.is_ok(), opens, "{id} {step}: {editor:?}");
            assert_eq!(messages(&app).len(), usize::from(!opens), "{id} {step}");
            let ctx = app.ctx().clone();
            for open in app.framework.dialogs.open_dialogs() {
                crate::dialogs::cancel(&mut app, &ctx, open.id).unwrap();
            }
            let kept = crate::filter_dialog::hidden_values(id, &step);
            assert_eq!(serde_json::Value::Object(kept), step, "{id}: OK draws where the step does");
        }
    }
}

#[test]
fn a_shape_layer_opens_the_dialog_as_before() {
    for (id, _) in DRAWINGS {
        let mut app = app();
        app.run("layer.newFillLayer.solidColor", json!({"color": "#808080"})).unwrap();
        choose(&mut app, id).unwrap();
        assert!(messages(&app).is_empty() && !app.framework.dialogs.open_dialogs().is_empty(), "{id}");
    }
}
