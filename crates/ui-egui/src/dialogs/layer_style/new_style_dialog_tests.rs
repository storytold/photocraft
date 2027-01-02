//! #30636: the Layer Style dialog's New Style… opens the New Style dialog over it, for the settings not applied yet. OK
//! stores only what is ticked and leaves the Layer Style dialog open and unchanged; Cancel stores nothing; neither adds
//! a history state.

use egui_kittest::kittest::Queryable as _;
use photocraft_engine::presets::styles::StylePreset;
use serde_json::json;

use super::tests::{app_with_layer, draft, edit, first_of, harness};
use super::*;
use crate::dialogs::new_style_dialog::open_id;
use crate::dialogs::testing;
use crate::new_layer_ui::testing::{fields, set};

fn styles(app: &PhotocraftApp) -> Vec<StylePreset> {
    app.session.presets().styles.iter().flat_map(|g| g.items.iter()).cloned().collect()
}

fn find(app: &PhotocraftApp, name: &str) -> Option<StylePreset> {
    styles(app).into_iter().find(|st| st.name == name)
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn new_style_opens_the_dialog_over_layer_style_and_cancel_keeps_both_as_they_were() {
    // A layer without effects still gets the dialog.
    let app = app_with_layer(16);
    let before = styles(&app).len();
    let history = past(&app);
    let mut h = harness(app);
    let id = open(h.state_mut(), None).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "New Style…").click();
    h.run_steps(3);
    let new = open_id(h.state()).expect("New Style… opens the New Style dialog");
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(new), "over the Layer Style dialog");
    let f = fields(h.state(), new);
    assert_eq!((f.text("name"), f.bool("includeEffects"), f.bool("includeBlending")), (Some("Style 1"), Some(true), Some(false)));
    assert_eq!(styles(h.state()).len(), before, "nothing is stored before OK");

    testing::cancel(h.state_mut(), new).unwrap();
    h.run_steps(3);
    assert!(open_id(h.state()).is_none());
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id), "the Layer Style dialog stays open");
    assert_eq!(styles(h.state()).len(), before, "Cancel stores nothing");
    assert_eq!(past(h.state()), history);
}

#[test]
fn ok_stores_the_pending_settings_that_are_ticked_and_leaves_the_layer_style_dialog_open() {
    let mut app = app_with_layer(16);
    app.run("layer.setProps", json!({"opacity": 0.7, "blend": "multiply"})).unwrap();
    let history = past(&app);
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "size", StyleValue::Number(9.0)));
    let mut h = harness(app);
    let pending = draft(h.state(), id).clone();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "New Style…").click();
    h.run_steps(3);
    let new = open_id(h.state()).expect("the New Style dialog");
    // The pending blending is away from the defaults, so the box starts on.
    assert_eq!(fields(h.state(), new).bool("includeBlending"), Some(true));
    set(h.state_mut(), new, "name", json!("Stroke Only")).unwrap();
    set(h.state_mut(), new, "includeBlending", json!(false)).unwrap();
    testing::confirm(h.state_mut(), new).unwrap();
    h.run_steps(3);
    let saved = find(h.state(), "Stroke Only").expect("OK stores the style");
    let [photocraft_doc::Effect::Stroke(st)] = saved.effects.as_slice() else { panic!("the pending stroke: {:?}", saved.effects) };
    assert_eq!(st.size, 9.0, "with the value not applied yet");
    assert_eq!((saved.blend, saved.opacity, saved.fill_opacity), (None, None, None), "without the blending options");
    assert_eq!(h.state().framework.dialogs.stack().top(), Some(id), "the Layer Style dialog is still open");
    assert_eq!(draft(h.state(), id), &pending, "and unchanged");

    super::tests::cancel(h.state_mut(), id);
    assert!(find(h.state(), "Stroke Only").is_some(), "cancelling the Layer Style dialog keeps the saved style");
    assert!(super::tests::layer_effects(&h.state().session).is_empty(), "and leaves the layer as it was");
    assert_eq!(past(h.state()), history, "no history state was added");
}

#[test]
fn ok_waits_for_a_box_and_an_empty_name_shows_an_alert() {
    let mut app = app_with_layer(16);
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    let mut h = harness(app);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "New Style…").click();
    h.run_steps(3);
    let new = open_id(h.state()).expect("the New Style dialog");
    let before = styles(h.state()).len();
    set(h.state_mut(), new, "includeEffects", json!(false)).unwrap();
    h.run_steps(2);
    assert!(testing::confirm(h.state_mut(), new).is_err(), "OK is greyed with both boxes off");
    set(h.state_mut(), new, "includeBlending", json!(true)).unwrap();
    set(h.state_mut(), new, "name", json!(" ")).unwrap();
    h.run_steps(2);
    assert!(testing::confirm(h.state_mut(), new).is_err(), "a name is needed");
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1, "an alert says so");
    assert_eq!(open_id(h.state()), Some(new), "the New Style dialog stays");
    let f = fields(h.state(), new);
    assert_eq!((f.bool("includeEffects"), f.bool("includeBlending")), (Some(false), Some(true)), "with its settings");
    assert_eq!(styles(h.state()).len(), before);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some());
}

/// The draft shows whole percents, but a layer at 99.8 % Opacity or Fill still starts the blending box on, as in the
/// Styles panel, and the saved value is the layer's own; an Opacity edited in the dialog is the pending one.
#[test]
fn a_fractional_opacity_or_fill_ticks_the_blending_box() {
    for fill in [false, true] {
        let mut app = app_with_layer(16);
        app.session
            .edit("fractional", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                if fill {
                    layer.fill_opacity = 0.998;
                } else {
                    layer.opacity = 0.998;
                }
                Ok(())
            })
            .unwrap();
        let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let (params, changed) = new_style_params(&app, id, layer).unwrap();
        assert!(changed, "99.8 % is a change (fill: {fill})");
        let key = if fill { "fillOpacity" } else { "opacity" };
        let saved = params[key].as_f64().unwrap();
        assert!((saved - 99.8).abs() < 0.01, "the layer's own value is kept, not 100: {saved}");
    }

    // An edit in the dialog wins over the layer's value.
    let mut app = app_with_layer(16);
    app.session
        .edit("fractional", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().opacity = 0.998;
            Ok(())
        })
        .unwrap();
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    edit(&mut app, id, |d| d.style.blending.opacity = 50.0);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let (params, changed) = new_style_params(&app, id, layer).unwrap();
    assert!(changed);
    assert_eq!(params["opacity"].as_f64(), Some(50.0));
}

/// With the effects left out the preview is the "none" swatch, also with the blending options included.
#[test]
fn the_preview_without_effects_is_the_none_swatch() {
    let mut app = app_with_layer(16);
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let (params, _) = new_style_params(&app, id, layer).unwrap();
    let none = photocraft_engine::presets::styles::thumbnail(
        &app.session,
        &StylePreset { name: "none".into(), effects: Vec::new(), blend: None, fill_opacity: None, opacity: None, builtin_reset: false },
        128,
    );
    let with = |fx: bool, blend: bool| crate::dialogs::new_style_dialog::preview_pixels(&app, &params, fx, blend);
    assert_eq!(with(false, true).as_deref(), Some(none.as_slice()));
    let shadow = with(true, false).expect("an effects preview");
    assert_ne!(shadow.as_slice(), none.as_slice(), "the shadow shows with the effects");
}
