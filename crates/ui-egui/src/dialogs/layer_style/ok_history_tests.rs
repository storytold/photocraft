//! #14850: a Layer Style confirmation is one undoable edit.

use super::{
    tests::{edit, first_of},
    *,
};
use photocraft_doc::Layer;

fn pixel_layer_app() -> Result<Box<PhotocraftApp>, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16}))?;
    app.run("layer.new.layer", json!({}))?;
    Ok(app)
}

fn layer(app: &PhotocraftApp) -> Option<&Layer> {
    let state = app.session.active()?;
    state.doc.layer(state.active_layer?)
}

#[test]
fn fill_stroke_and_global_light_undo_and_redo_together() {
    let mut app = pixel_layer_app().unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    let initial_effects = layer(&app).unwrap().effects.clone();
    let initial_light = app.session.active().unwrap().doc.global_light;
    let before = app.session.active().unwrap().history.entries().len();
    let id = open(&mut app, Some(BLENDING)).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |draft| {
        draft.style.blending.fill_opacity = 40.0;
        draft.style.global_light = 45.0;
        draft.set_param(stroke, "size", StyleValue::Number(7.0));
    });
    crate::dialogs::testing::confirm(&mut app, id).unwrap();

    assert_eq!(&app.session.active().unwrap().history.entries()[before..], ["Layer Style"]);
    assert_eq!(layer(&app).unwrap().fill_opacity, 0.4);
    let edited_effects = layer(&app).unwrap().effects.clone();
    assert!(matches!(&edited_effects.items[0], photocraft_doc::Effect::Stroke(stroke) if stroke.size == 7.0));
    assert_eq!(app.session.active().unwrap().doc.global_light.angle, 45.0);

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(layer(&app).unwrap().fill_opacity, 1.0);
    assert_eq!(layer(&app).unwrap().effects, initial_effects);
    assert_eq!(app.session.active().unwrap().doc.global_light, initial_light);

    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(layer(&app).unwrap().fill_opacity, 0.4);
    assert_eq!(layer(&app).unwrap().effects, edited_effects);
    assert_eq!(app.session.active().unwrap().doc.global_light.angle, 45.0);
}

#[test]
fn cancel_leaves_history_name_and_opacity_unchanged() {
    let mut app = pixel_layer_app().unwrap();
    let before = app.session.active().unwrap().history.entries().to_vec();
    let name = layer(&app).unwrap().name.clone();
    let id = open(&mut app, Some(BLENDING)).unwrap();
    edit(&mut app, id, |draft| {
        draft.style.blending.opacity = 70.0;
        draft.name = Some("Renamed".into());
    });
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(app.framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_none());
    assert_eq!(app.session.active().unwrap().history.entries(), before.as_slice());
    assert_eq!(layer(&app).unwrap().opacity, 1.0);
    assert_eq!(layer(&app).unwrap().name, name);
}

#[test]
fn unchanged_ok_adds_at_most_one_step() {
    let mut app = pixel_layer_app().unwrap();
    let before = app.session.active().unwrap().history.entries().len();
    let id = open(&mut app, None).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let entries = app.session.active().unwrap().history.entries();
    assert!(entries.len() <= before + 1);
    if let Some(label) = entries.get(before) {
        assert_eq!(label, "Layer Style");
    }
}

#[test]
fn rejected_effect_keeps_opacity_and_history_unchanged() {
    let mut app = pixel_layer_app().unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    let initial_effects = layer(&app).unwrap().effects.clone();
    let before = app.session.active().unwrap().history.entries().to_vec();
    let id = open(&mut app, Some(BLENDING)).unwrap();
    edit(&mut app, id, |draft| {
        draft.style.blending.opacity = 70.0;
        draft.style.effects[0].params.0.insert("fx".into(), StyleValue::Other("{}".into()));
    });
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(app.ui.status_error);

    assert_eq!(app.session.active().unwrap().history.entries(), before.as_slice());
    assert_eq!(layer(&app).unwrap().opacity, 1.0);
    assert_eq!(layer(&app).unwrap().effects, initial_effects);
}
