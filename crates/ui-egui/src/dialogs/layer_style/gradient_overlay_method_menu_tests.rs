//! #14903: the Gradient Overlay page's Method list reads Perceptual, Linear, Classic, Smooth, top to bottom, as the
//! reference application's does (the list is the framework's page, storytold/craft-libs#3035). A new overlay shows one
//! of those methods. Custom is offered, first, only for an overlay without a recorded method (a baked curve, as older
//! PSD imports leave it), which keeps its exact gradient until a method is picked.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::Effect;
use serde_json::json;

use super::tests::{DialogId, EffectKind, app_with_layer, ok};
use super::{open, take};
use crate::PhotocraftApp;

/// The methods the list offers, top to bottom.
const METHODS: [&str; 4] = ["Perceptual", "Linear", "Classic", "Smooth"];

/// The dialog host alone, tall enough that the Gradient Overlay page and its open Method list fit.
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1500.0, 1600.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            take(app, ui.ctx());
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The active layer's first effect.
fn effect(app: &PhotocraftApp) -> &Effect {
    let state = app.session.active().unwrap();
    &state.doc.layer(state.active_layer.unwrap()).unwrap().effects.items[0]
}

/// Layer > Layer Style > Gradient Overlay...: the dialog on the layer's overlay, or on a new one.
fn open_gradient(h: &mut Harness<'static, Box<PhotocraftApp>>) -> DialogId {
    let id = open(h.state_mut(), Some(EffectKind::GradientOverlay.key())).expect("the Layer Style dialog opens");
    h.run_steps(6);
    id
}

/// The value the Method field shows, and its list's entries top to bottom, read by opening the list.
fn method_list(h: &mut Harness<'static, Box<PhotocraftApp>>) -> (Option<String>, Vec<String>) {
    let field = h.get_by_role_and_label(Role::ComboBox, "Method");
    let (shown, at) = (field.value(), field.rect());
    field.click();
    h.run_steps(6);
    // The list opens under the field: its rows share the field's columns.
    let mut options: Vec<_> = h
        .query_all_by_role(Role::ListBoxOption)
        .filter(|n| n.rect().left() < at.right() && n.rect().right() > at.left())
        .map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default()))
        .collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    (shown, options.into_iter().map(|(_, label)| label).collect())
}

/// An overlay without a recorded method, as older PSD imports and method commands leave it: a baked curve.
fn baked_overlay(app: &mut PhotocraftApp) {
    use photocraft_color::Color;
    use photocraft_io::{GradientMethod, bake_gradient};

    app.run("layer.layerStyle.gradientOverlay", json!({})).unwrap();
    let state = app.session.active_mut().unwrap();
    let layer = state.active_layer.unwrap();
    let fx = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(layer).unwrap().effects.items[0];
    let Effect::GradientOverlay { gradient, interpolation, .. } = fx else { panic!("expected a Gradient Overlay") };
    gradient.stops = bake_gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], &[0.5], 1.0, GradientMethod::Classic);
    *interpolation = None;
}

#[test]
fn a_new_overlay_lists_the_methods_in_the_reference_order_and_shows_one_of_them() {
    let mut h = harness(app_with_layer(32));
    let id = open_gradient(&mut h);
    let (shown, names) = method_list(&mut h);
    assert_eq!(names, METHODS, "{names:?}");
    let shown = shown.expect("the Method field shows a value");
    assert!(METHODS.contains(&shown.as_str()), "a new overlay shows one of the methods, not {shown:?}");

    // Committed with OK and opened again, the overlay still shows that method, with no Custom entry.
    ok(h.state_mut(), id);
    h.run_steps(4);
    open_gradient(&mut h);
    let (reopened, names) = method_list(&mut h);
    assert_eq!(names, METHODS, "{names:?}");
    assert_eq!(reopened.as_deref(), Some(shown.as_str()));
}

#[test]
fn an_overlay_with_a_recorded_method_shows_it_without_custom() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"from": "#ff0000", "to": "#0000ff", "method": "classic"})).unwrap();
    let mut h = harness(app);
    open_gradient(&mut h);
    let (shown, names) = method_list(&mut h);
    assert_eq!(names, METHODS, "{names:?}");
    assert_eq!(shown.as_deref(), Some("Classic"));
}

#[test]
fn an_overlay_without_a_method_offers_custom_first_and_keeps_its_curve_until_a_pick() {
    let mut app = app_with_layer(32);
    baked_overlay(&mut app);
    let original = effect(&app).clone();
    let mut h = harness(app);

    let id = open_gradient(&mut h);
    let (shown, names) = method_list(&mut h);
    assert_eq!(shown.as_deref(), Some("Custom"));
    assert_eq!(names, ["Custom", "Perceptual", "Linear", "Classic", "Smooth"], "{names:?}");
    ok(h.state_mut(), id);
    h.run_steps(4);
    assert_eq!(effect(h.state()), &original, "OK without a method pick keeps the imported curve exactly");

    let id = open_gradient(&mut h);
    let _ = method_list(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Smooth").click();
    h.run_steps(6);
    ok(h.state_mut(), id);
    h.run_steps(4);
    assert_ne!(effect(h.state()), &original, "the picked method rebuilds the curve");

    open_gradient(&mut h);
    let (shown, names) = method_list(&mut h);
    assert_eq!(shown.as_deref(), Some("Smooth"));
    assert_eq!(names, METHODS, "once a method is picked the list has no Custom entry: {names:?}");
}
