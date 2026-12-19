//! #15895: a new Inner Shadow keeps its own angle apart from the shared light. The reference application stores a local
//! angle of 90 for it: unticking Use Global Light on a new effect shows Angle 90 while the shared light stays at 120, and
//! Reset to Default restores the factory values without moving the shared light. The page groups its rows under the
//! Structure and Quality titles.
//!
//! The draft keeps the own angle as `localAngle` (craft-libs). Reset to Default wrote the stored default's keys in key
//! order, so `angle` came before `useGlobalLight`: turning the check back on kept the reset angle (the shared 120) as
//! the effect's own, a reset on a lit effect kept the angle typed before, and an `angle` written while the effect was
//! still lit moved the shared light.

use craft::imaging::layer_style::{EffectId, EffectKind, LayerStyle, StyleValue};
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::tests::{app_with_layer, defaults, draft, edit, first_of, harness, ok};
use super::{DialogId, open, reset_to_default};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The reference application's own angle of a new Inner Shadow (measured, from the issue).
const MEASURED_OWN_ANGLE: f64 = 90.0;

/// Layer > Layer Style > Inner Shadow… on a layer with no effects: the dialog opens on a new Inner Shadow.
fn open_inner_shadow(app: &mut PhotocraftApp) -> (DialogId, EffectId) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.layerStyle.innerShadow", json!({})).unwrap();
    let id = app.layer_style_target.expect("the Layer Style dialog is open").0;
    (id, first_of(app, id, EffectKind::InnerShadow))
}

fn num(style: &LayerStyle, id: EffectId, key: &str) -> Option<f64> {
    style.effect(id).and_then(|e| e.params.number(key))
}

fn lit(style: &LayerStyle, id: EffectId) -> Option<bool> {
    style.effect(id).and_then(|e| e.params.bool("useGlobalLight"))
}

fn use_global_light_shown(h: &H) -> Option<Toggled> {
    h.get_by_role_and_label(Role::CheckBox, "Use Global Light").accesskit_node().toggled()
}

/// A click on the page's Use Global Light check.
fn click_use_global_light(h: &mut H) {
    h.get_by_role_and_label(Role::CheckBox, "Use Global Light").click();
    h.run_steps(3);
}

/// A click on the page's Reset to Default button.
fn click_reset(h: &mut H) {
    h.get_by_label("Reset to Default").click();
    h.run_steps(3);
}

fn documents_light(app: &PhotocraftApp) -> f32 {
    app.session.active().unwrap().doc.global_light.angle
}

/// Done when: unticking Use Global Light on a new Inner Shadow shows Angle 90, and the shared light stays at its value;
/// OK keeps the document's Global Light. Guard: passes before the reset fix (the pin brought the draft's own angle); it
/// pins that the app's page defaults keep the factory `localAngle`.
#[test]
fn a_new_inner_shadow_shows_its_own_angle_once_use_global_light_is_off() {
    let mut app = app_with_layer(32);
    let light = documents_light(&app);
    let (id, shadow) = open_inner_shadow(&mut app);
    let mut h = harness(app);
    assert_eq!(use_global_light_shown(&h), Some(Toggled::True), "a new Inner Shadow starts lit by the shared light");
    assert_eq!(num(&draft(h.state(), id).style, shadow, "angle"), Some(f64::from(light)), "the lit page shows the shared light");
    click_use_global_light(&mut h);
    assert_eq!(use_global_light_shown(&h), Some(Toggled::False));
    let style = &draft(h.state(), id).style;
    assert_eq!(num(style, shadow, "angle"), Some(MEASURED_OWN_ANGLE), "unticked, the page shows the effect's own angle");
    assert_ne!(num(style, shadow, "angle"), Some(f64::from(style.global_light)), "the own angle is not the shared one");
    assert_eq!(style.global_light, light, "unticking does not move the shared light");
    ok(h.state_mut(), id);
    assert_eq!(documents_light(h.state()), light, "OK leaves the document's Global Light alone");
}

/// Done when: Reset to Default restores the factory values and leaves the shared light alone. The usual case: untick,
/// type an angle and a size, reset. Fails without the fix: the reset wrote `angle` (the shared 120) before turning Use
/// Global Light on, and turning it on kept that 120 as the effect's own angle, so unticking again showed 120, not 90.
#[test]
fn reset_to_default_brings_back_the_inner_shadows_own_angle() {
    let mut app = app_with_layer(32);
    let light = documents_light(&app);
    let (id, shadow) = open_inner_shadow(&mut app);
    let mut h = harness(app);
    click_use_global_light(&mut h);
    // What the Angle and Size rows do when 30 and 20 are typed.
    edit(h.state_mut(), id, |d| {
        d.set_param(shadow, "angle", StyleValue::Number(30.0));
        d.set_param(shadow, "size", StyleValue::Number(20.0));
    });
    click_reset(&mut h);
    let style = &draft(h.state(), id).style;
    assert_eq!(lit(style, shadow), Some(true), "Use Global Light is back on");
    assert_eq!(style.global_light, light, "the reset does not move the shared light");
    assert_eq!(num(style, shadow, "angle"), Some(f64::from(light)), "the lit Angle shows the shared light");
    assert_eq!(num(style, shadow, "size"), defaults(EffectKind::InnerShadow).number("size"), "Size went back to its default");
    assert_ne!(num(style, shadow, "size"), Some(20.0), "the typed Size is gone");
    click_use_global_light(&mut h);
    let style = &draft(h.state(), id).style;
    assert_eq!(
        num(style, shadow, "angle"),
        Some(MEASURED_OWN_ANGLE),
        "unticking after the reset shows the factory own angle, not the typed 30 or the shared light"
    );
    assert_eq!(style.global_light, light, "unticking does not move the shared light");
}

/// Reset to Default on a lit Inner Shadow whose own angle was typed before, with the shared light moved to 45 in the
/// dialog: the page keeps showing 45, the shared light stays at 45, and the own angle goes back to the factory one. Fails
/// without the fix: a lit reset left the typed own angle (30) in place.
#[test]
fn reset_to_default_on_a_lit_inner_shadow_keeps_the_moved_light_and_resets_the_own_angle() {
    let mut app = app_with_layer(32);
    let (id, shadow) = open_inner_shadow(&mut app);
    let mut h = harness(app);
    // Lit: what the Angle row does when 45 is typed (the shared light moves to 45).
    edit(h.state_mut(), id, |d| d.set_param(shadow, "angle", StyleValue::Number(45.0)));
    assert_eq!(draft(h.state(), id).style.global_light, 45.0, "a lit Angle edits the shared light");
    click_use_global_light(&mut h);
    edit(h.state_mut(), id, |d| d.set_param(shadow, "angle", StyleValue::Number(30.0)));
    click_use_global_light(&mut h);
    assert_eq!(use_global_light_shown(&h), Some(Toggled::True));
    click_reset(&mut h);
    let style = &draft(h.state(), id).style;
    assert_eq!(style.global_light, 45.0, "the reset does not move the shared light");
    assert_eq!(num(style, shadow, "angle"), Some(45.0), "the lit Angle shows the shared light");
    click_use_global_light(&mut h);
    let style = &draft(h.state(), id).style;
    assert_eq!(num(style, shadow, "angle"), Some(MEASURED_OWN_ANGLE), "the own angle typed before the reset is gone");
    assert_eq!(style.global_light, 45.0, "unticking does not move the shared light");
    ok(h.state_mut(), id);
    assert_eq!(documents_light(h.state()), 45.0, "OK applies the dialog's shared light");
}

/// A saved default with Use Global Light off and its own angle 77, reset on an Inner Shadow that was ticked on: the
/// page shows the saved 77 with the check off, and the shared light stays where it was. Fails without the fix: the
/// reset wrote `angle` 77 while the effect was still lit, which moved the shared light to 77.
#[test]
fn reset_to_an_unlit_saved_default_leaves_the_shared_light_alone() {
    let mut app = app_with_layer(32);
    let light = documents_light(&app);
    let mut saved = app.run("layer.layerStyle.defaultFor", json!({"kind": "innerShadow"})).unwrap()["params"].clone();
    saved["useGlobalLight"] = json!(false);
    saved["angle"] = json!(77.0);
    app.run("layer.layerStyle.makeDefault", json!({"kind": "innerShadow", "params": saved})).unwrap();
    let (id, shadow) = open_inner_shadow(&mut app);
    let mut h = harness(app);
    assert_eq!(use_global_light_shown(&h), Some(Toggled::False), "the new effect starts from the saved default");
    click_use_global_light(&mut h);
    assert_eq!(lit(&draft(h.state(), id).style, shadow), Some(true));
    click_reset(&mut h);
    let style = &draft(h.state(), id).style;
    assert_eq!(lit(style, shadow), Some(false), "the saved default's check is off");
    assert_eq!(num(style, shadow, "angle"), Some(77.0), "the saved default's own angle");
    assert_eq!(style.global_light, light, "the reset does not move the shared light to the saved angle");
    ok(h.state_mut(), id);
    assert_eq!(documents_light(h.state()), light, "OK leaves the document's Global Light alone");
}

/// Done when: the Inner Shadow page shows the Structure and Quality group titles. Guard: the titles come from craft-libs'
/// page; this checks that the app's Inner Shadow page shows both, with Use Global Light between them and Anti-aliased
/// under Quality.
#[test]
fn the_inner_shadow_page_titles_its_structure_and_quality_groups() {
    let mut app = app_with_layer(32);
    open_inner_shadow(&mut app);
    let h = harness(app);
    let structure = h.get_by_role_and_label(Role::Heading, "Structure").rect();
    let quality = h.get_by_role_and_label(Role::Heading, "Quality").rect();
    let global = h.get_by_role_and_label(Role::CheckBox, "Use Global Light").rect();
    let anti_aliased = h.get_by_role_and_label(Role::CheckBox, "Anti-aliased").rect();
    assert!(structure.bottom() <= global.top(), "Use Global Light sits under the Structure title");
    assert!(global.bottom() <= quality.top(), "the Quality title comes after the Structure rows");
    assert!(quality.bottom() <= anti_aliased.top(), "Anti-aliased sits under the Quality title");
}

/// Makes `{"angle": 77}` the saved default of `kind`: a partial default with no Use Global Light of its own.
fn save_angle_only_default(app: &mut PhotocraftApp, kind: &str) {
    app.run("layer.layerStyle.makeDefault", json!({"kind": kind, "params": {"angle": 77.0}})).unwrap();
}

/// A saved default with only an angle, reset on a Drop Shadow that was ticked off: the factory check (on) comes back,
/// so the effect is lit and the saved angle must not reach the shared light. Fails without the review fix: Use Global
/// Light went on first and the saved 77 was then written to the lit effect, moving the shared light to 77.
#[test]
fn reset_to_an_angle_only_default_on_an_unlit_drop_shadow_leaves_the_shared_light_alone() {
    let mut app = app_with_layer(32);
    let light = documents_light(&app);
    save_angle_only_default(&mut app, "dropShadow");
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    let shadow = first_of(&app, id, EffectKind::DropShadow);
    edit(&mut app, id, |d| d.set_param(shadow, "useGlobalLight", StyleValue::Bool(false)));
    reset_to_default(&mut app, id, shadow);
    let style = &draft(&app, id).style;
    assert_eq!(lit(style, shadow), Some(true), "the factory check comes back");
    assert_eq!(style.global_light, light, "the reset does not move the shared light to the saved angle");
    ok(&mut app, id);
    assert_eq!(documents_light(&app), light, "OK leaves the document's Global Light alone");
}

/// The same partial default on a lit Inner Shadow (whose factory values are not merged in): the effect stays lit and
/// the shared light stays where it was. Fails without the review fix: the saved 77 was written to the lit effect.
#[test]
fn reset_to_an_angle_only_default_on_a_lit_inner_shadow_leaves_the_shared_light_alone() {
    let mut app = app_with_layer(32);
    let light = documents_light(&app);
    save_angle_only_default(&mut app, "innerShadow");
    let (id, shadow) = open_inner_shadow(&mut app);
    assert_eq!(lit(&draft(&app, id).style, shadow), Some(true), "the new effect starts lit");
    reset_to_default(&mut app, id, shadow);
    let style = &draft(&app, id).style;
    assert_eq!(lit(style, shadow), Some(true), "the effect stays lit");
    assert_eq!(style.global_light, light, "the reset does not move the shared light to the saved angle");
    assert_eq!(num(style, shadow, "angle"), Some(f64::from(light)), "the lit Angle shows the shared light");
}

/// A Drop Shadow made by a script with the default values, opened, reset and confirmed with OK, is no edit: the next
/// new Drop Shadow still starts from the last one the user committed. Fails without the review fix: the own angle the
/// reset writes made the loaded effect count as edited, so OK replaced the remembered Size 33 with the default.
#[test]
fn reset_on_an_unchanged_loaded_drop_shadow_keeps_the_remembered_values() {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    let shadow = first_of(&app, id, EffectKind::DropShadow);
    edit(&mut app, id, |d| d.set_param(shadow, "size", StyleValue::Number(33.0)));
    ok(&mut app, id);

    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerStyle.dropShadow", json!({})).unwrap();
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    let loaded = first_of(&app, id, EffectKind::DropShadow);
    assert_ne!(num(&draft(&app, id).style, loaded, "size"), Some(33.0), "the script's shadow has the default Size");
    reset_to_default(&mut app, id, loaded);
    ok(&mut app, id);

    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let id = open(&mut app, Some(EffectKind::DropShadow.key())).unwrap();
    let next = first_of(&app, id, EffectKind::DropShadow);
    assert_eq!(num(&draft(&app, id).style, next, "size"), Some(33.0), "a new Drop Shadow starts from the last edited OK");
}
