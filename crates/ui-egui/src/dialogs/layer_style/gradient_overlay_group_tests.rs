//! #16710: a new overlay's picker names the factory gradient "Gray, White" (grey 215 to white) until the
//! gradient is edited, as the reference application does. The page's one Gradient group is craft-libs' own trial
//! (gradient_overlay_shows_its_controls_in_one_gradient_group).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_engine::presets::PresetsExt as _;

use super::open;
use super::tests::{ColorStop, DialogId, EffectKind, GradientStops, Srgba, StyleValue, app_with_layer, edit, first_of, harness, layer_effects, ok};
use crate::PhotocraftApp;

type Page = Harness<'static, Box<PhotocraftApp>>;

/// The Layer Style dialog open on a new Gradient Overlay, drawn.
fn new_overlay_page() -> (Page, DialogId) {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).expect("the Layer Style dialog opens");
    let mut h = harness(app);
    h.run_steps(3);
    (h, id)
}

/// The name the Gradient field's preset select shows.
fn gradient_name(h: &Page) -> Option<String> {
    h.query_all_by_role_and_label(Role::ComboBox, "Gradient").next().and_then(|field| field.value())
}

/// Done when: a new Gradient Overlay shows the gradient name "Gray, White" in the picker until the gradient is edited,
/// also after an OK and a reopen.
#[test]
fn a_new_overlay_names_its_factory_gradient_until_the_gradient_is_edited() {
    let (mut h, id) = new_overlay_page();
    assert_eq!(gradient_name(&h).as_deref(), Some("Gray, White"), "a new overlay shows the factory gradient by name");

    // Committed and opened again: the stored stops come back to the page equal to the factory ones.
    ok(h.state_mut(), id);
    assert_eq!(layer_effects(&h.state().session).len(), 1, "OK stores the overlay");
    let id = open(h.state_mut(), Some(EffectKind::GradientOverlay.key())).expect("the Layer Style dialog opens again");
    h.run_steps(3);
    assert_eq!(gradient_name(&h).as_deref(), Some("Gray, White"), "the stored factory overlay shows the factory gradient by name");

    let overlay = first_of(h.state(), id, EffectKind::GradientOverlay);
    let red_to_blue = GradientStops::new(vec![ColorStop::new(0.0, Srgba::rgb(1.0, 0.0, 0.0)), ColorStop::new(1.0, Srgba::rgb(0.0, 0.0, 1.0))]);
    edit(h.state_mut(), id, |d| d.set_param(overlay, "stops", StyleValue::Gradient(red_to_blue)));
    h.run_steps(3);
    let edited = gradient_name(&h);
    assert!(edited.is_some() && edited.as_deref() != Some("Gray, White"), "an edited gradient is no longer named as the factory one: {edited:?}");
}

/// A library gradient the user named "Gray, White" keeps the only entry of that name, so the page's pick by name applies
/// the user's stops, not the factory ones.
#[test]
fn a_library_gradient_named_like_the_factory_one_is_not_shadowed() {
    let mut app = app_with_layer(32);
    let group = app.session.presets_mut().gradients.iter_mut().find(|g| !g.items.is_empty()).expect("the built-in library holds gradients");
    group.items[0].name = "Gray, White".to_string();
    let named: Vec<_> = super::gradient_presets(&app).into_iter().flat_map(|g| g.presets).filter(|(name, _)| name == "Gray, White").collect();
    assert_eq!(named.len(), 1, "one entry of that name, so the first-match pick cannot reach the factory one");
    let factory = super::gradient_field::stops_from_json(&super::defaults("gradientOverlay")).expect("the factory gradient reads");
    assert!(named[0].1 != factory, "the entry is the library's gradient, not the factory one");
}
