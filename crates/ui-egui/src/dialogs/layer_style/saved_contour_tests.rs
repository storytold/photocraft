//! Cove - Deep and Cone got new points (#26898): a contour saved with the old ones keeps its curve through the dialog.

use craft::imaging::layer_style::{Contour as Picked, EffectKind, StyleValue};
use photocraft_doc::{Contour, Effect, Effects};
use photocraft_engine::layer_style::{builtin_contour, contour_from_param, contour_param, contours_from_shc};
use serde_json::{Value, json};

use super::contour::{contour_file, from_param, to_param};
use super::tests::{app_with_layer, edit, first_of};
use super::{DialogId, apply_style_preset};
use crate::PhotocraftApp;

/// The moved points: the preset, its input before and since.
const MOVED: [(&str, f32, f32); 2] = [("Cove - Deep", 0.773, 0.75), ("Cone", 0.977, 0.974)];

/// The built-in contour `name` with the points it had before.
fn saved(name: &str) -> Contour {
    let (_, before, since) = MOVED.into_iter().find(|moved| moved.0 == name).unwrap();
    let Some(Contour::Custom { name, mut points, corners }) = builtin_contour(name) else { panic!("{name} is built in") };
    points.iter_mut().find(|p| p.input == since).unwrap().input = before;
    Contour::Custom { name, points, corners }
}

/// Every effect with contours, all of them `contour`.
fn effects(contour: &Value) -> Vec<(&'static str, Value)> {
    let one = json!({"contour": contour});
    let bevel = json!({"glossContour": contour, "contour": true, "contourName": contour});
    vec![
        ("dropShadow", one.clone()),
        ("innerShadow", one.clone()),
        ("outerGlow", one.clone()),
        ("innerGlow", one.clone()),
        ("satin", one),
        ("bevelEmboss", bevel),
    ]
}

fn contours(effects: &Effects) -> Vec<Contour> {
    let of = |effect: &Effect| match effect {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => vec![s.contour.clone()],
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => vec![g.contour.clone()],
        Effect::Satin(s) => vec![s.contour.clone()],
        Effect::BevelEmboss(b) => vec![b.gloss_contour.clone(), b.contour.as_ref().unwrap().contour.clone()],
        _ => Vec::new(),
    };
    effects.items.iter().flat_map(of).collect()
}

fn layer_contours(app: &PhotocraftApp) -> Vec<Contour> {
    let state = app.session.active().unwrap();
    contours(&state.doc.layer(state.active_layer.unwrap()).unwrap().effects)
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.layerStyle.dropShadow", json!({})).unwrap();
    app.layer_style_target.unwrap().0
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: StyleValue) {
    let shadow = first_of(app, id, EffectKind::DropShadow);
    edit(app, id, |draft| draft.set_param(shadow, key, value));
}

fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    crate::dialogs::testing::confirm(app, id).unwrap();
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

#[test]
fn ok_keeps_every_contour_of_an_older_document() {
    for (name, ..) in MOVED {
        let old = saved(name);
        let mut app = app_with_layer(32);
        for (effect, params) in effects(&contour_param(&old)) {
            app.run(&format!("layer.layerStyle.{effect}"), params).unwrap();
        }
        assert_eq!(layer_contours(&app), vec![old.clone(); 7], "{name}: the layer holds the old curve");
        let id = open(&mut app);
        set(&mut app, id, "opacity", StyleValue::Number(33.0));
        confirm(&mut app, id);
        assert_eq!(layer_contours(&app), vec![old; 7], "{name}: OK keeps it");
    }
}

#[test]
fn a_style_saved_before_keeps_its_contours_when_the_dialog_applies_it() {
    for (name, ..) in MOVED {
        let old = saved(name);
        let mut app = app_with_layer(32);
        let entries: Vec<Value> = effects(&contour_param(&old)).into_iter().map(|(effect, params)| json!([effect, params])).collect();
        app.run("style.presets.new", json!({"name": "Before", "effects": entries})).unwrap();
        let id = open(&mut app);
        apply_style_preset(&mut app, id, "Before");
        confirm(&mut app, id);
        assert_eq!(layer_contours(&app), vec![old; 7], "{name}");
    }
}

#[test]
fn picking_the_preset_replaces_an_older_curve_of_its_name() {
    for (name, ..) in MOVED {
        let mut app = app_with_layer(32);
        app.run("layer.layerStyle.dropShadow", json!({"contour": contour_param(&saved(name))})).unwrap();
        let id = open(&mut app);
        set(&mut app, id, "contour", StyleValue::Contour(Picked::preset(name).unwrap()));
        confirm(&mut app, id);
        assert_eq!(layer_contours(&app), [builtin_contour(name).unwrap()], "{name}");
    }
}

#[test]
fn an_older_curve_goes_through_the_dialog_unchanged() {
    for (name, ..) in MOVED {
        let old = contour_param(&saved(name));
        assert!(old.is_object(), "{name} is sent as its curve");
        assert_eq!(to_param(&from_param(&old).unwrap()), old, "{name}");
    }
}

/// The editor's Save… of an unchanged preset holds the new point, that of a curve saved before its old one.
#[test]
fn a_saved_file_holds_the_curve_the_layer_draws() {
    let level = |input: f32| (input * 255.0).round() as i32;
    let levels = |contour: &Value| -> Vec<i32> {
        let file = contours_from_shc(&contour_file(&from_param(contour).unwrap()).unwrap()).unwrap();
        assert_eq!(file.len(), 1, "one curve");
        let Some(Contour::Custom { points, .. }) = contour_from_param(&file[0]) else { panic!("a curve: {file:?}") };
        points.iter().map(|p| level(p.input)).collect()
    };
    for (name, before, since) in MOVED {
        let holds = |contour: &Value, input: f32| levels(contour).contains(&level(input));
        let (preset, old) = (json!(name), contour_param(&saved(name)));
        assert!(holds(&preset, since) && !holds(&preset, before), "{name}: {:?}", levels(&preset));
        assert!(holds(&old, before) && !holds(&old, since), "{name}, saved before: {:?}", levels(&old));
    }
}
