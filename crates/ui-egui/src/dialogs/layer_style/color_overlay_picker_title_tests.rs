//! #14871: the Color Overlay's swatch opens a picker titled "Color Picker (Overlay Color)"; Cancel keeps the colour, OK
//! applies it to the page and the preview follows the picker; an effect not measured yet keeps the shared title.
use craft::imaging::layer_style::EffectKind;
use craft::theme::Srgba;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;

use super::open;
use super::tests::{DialogId, LayerStyle, LayerStylePage, StyleValue, app_with_layer, cancel, draft, harness, ok, param};
use crate::{PhotocraftApp, color_picker_ui};

const OVERLAY: &str = "Color Picker (Overlay Color)";

/// The Layer Style dialog on a new effect of `kind`.
fn dialog(kind: EffectKind) -> (Box<PhotocraftApp>, DialogId) {
    let mut app = app_with_layer(64);
    let id = open(&mut app, Some(kind.key())).unwrap();
    (app, id)
}

/// The shown effect's colour in `style`.
fn color(app: &PhotocraftApp, id: DialogId, style: &LayerStyle) -> Srgba {
    let LayerStylePage::Effect(effect) = draft(app, id).page else { panic!("an effect page is shown") };
    let Some(StyleValue::Color(c)) = param(style, effect, "color") else { panic!("the effect has a colour") };
    c
}

/// Opens the picker of the shown effect's colour and picks `hex` in it.
fn pick(app: &mut PhotocraftApp, id: DialogId, hex: &str) -> DialogId {
    let LayerStylePage::Effect(effect) = draft(app, id).page else { panic!("an effect page is shown") };
    let picker = super::color_picker::open(app, id.value(), &effect.key(), "color", None).unwrap();
    color_picker_ui::testing::set_color(app, picker, hex);
    picker
}

#[test]
fn the_color_overlay_swatch_opens_the_overlay_color_picker() {
    let (app, _) = dialog(EffectKind::ColorOverlay);
    let mut h = harness(app);
    h.get_by_role_and_label(Role::ColorWell, "Color").click();
    h.run_steps(4);
    assert!(h.query_all_by_label(OVERLAY).next().is_some(), "the Color Overlay's picker names the overlay");
}

#[test]
fn other_effects_keep_the_shared_picker_title() {
    let (app, _) = dialog(EffectKind::Stroke);
    let mut h = harness(app);
    h.get_by_role_and_label(Role::ColorWell, "Color").click();
    h.run_steps(4);
    assert!(h.query_all_by_label("Color Picker (Layer Style Color)").next().is_some());
    assert!(h.query_all_by_label(OVERLAY).next().is_none());
}

#[test]
fn cancel_keeps_the_overlay_colour_and_ok_applies_it() {
    let (mut app, id) = dialog(EffectKind::ColorOverlay);
    let original = draft(&app, id).style.clone();
    let wanted = Srgba::from_hex("#23a567").unwrap();

    let picker = pick(&mut app, id, "#23a567");
    let shown = super::color_picker::preview_style(&app).unwrap();
    assert!(color(&app, id, &shown).same_rgb8(wanted), "the preview follows the picker");
    cancel(&mut app, picker);
    assert_eq!(draft(&app, id).style, original, "Cancel keeps the overlay colour");

    let picker = pick(&mut app, id, "#23a567");
    ok(&mut app, picker);
    assert!(color(&app, id, &draft(&app, id).style).same_rgb8(wanted), "OK applies it to the page");
}
