//! #22230: the Stroke page's Fill Type, Color or Gradient; each paint's rows show only while it is picked, and OK
//! strokes with the picked paint.

use craft::imaging::layer_style::{EffectKind, StyleValue};
use craft::theme::Srgba;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::effects::FxPaint;
use photocraft_doc::{Document, Effect, StrokeFx};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use super::tests::{app_with_layer, draft, edit, first_of, harness, ok, param};
use super::{open, preview_document, save_new_style};
use crate::PhotocraftApp;

/// A gradient stroke with three colour stops, transparency stops and a Scale between whole percents (what a file
/// or a script can hold and the page's slider can't show exactly).
fn gradient_stroke() -> serde_json::Value {
    json!({
        "size": 4,
        "stops": [[0, "#ff0000"], [0.4, "#00ff00"], [1, "#0000ff"]],
        "opacityStops": [[0, 100], [1, 40]],
        "style": "reflected", "angle": 30, "scale": 72.5, "reverse": true,
    })
}

fn stroke_of(doc: &Document) -> Option<StrokeFx> {
    doc.layers.iter().flat_map(|layer| layer.effects.items.iter()).find_map(|e| match e {
        Effect::Stroke(stroke) => Some(stroke.clone()),
        _ => None,
    })
}

/// The stroke of the active document, as committed.
fn committed(app: &PhotocraftApp) -> Option<StrokeFx> {
    stroke_of(&app.session.active().unwrap().doc)
}

/// The paint of the stroke the open dialog previews.
fn previewed(app: &PhotocraftApp) -> Option<FxPaint> {
    let (preview, _) = preview_document(app).expect("the dialog previews its draft");
    stroke_of(&preview).map(|stroke| stroke.paint)
}

/// Whether the dialog shows a select named `label`.
fn select_shown(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_all_by_role(Role::ComboBox).any(|n| n.accesskit_node().label().as_deref() == Some(label))
}

/// Done when: a new Stroke page shows Fill Type with no gradient rows and previews a colour stroke; picking Gradient
/// shows the gradient rows in the next pass and previews a gradient stroke, and OK stores it.
#[test]
fn picking_gradient_swaps_the_rows_and_ok_strokes_with_the_gradient() {
    let mut app = app_with_layer(32);
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let mut h = harness(app);
    h.run_steps(3);
    assert!(select_shown(&h, "Fill Type"), "the Stroke page has a Fill Type");
    assert!(!select_shown(&h, "Style"), "no gradient rows while the fill is Color");
    assert!(matches!(previewed(h.state()), Some(FxPaint::Color(_))), "a new stroke is a colour stroke");

    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Fill Type")).expect("the Fill Type field").click();
    h.run_steps(3);
    h.query_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some("Gradient")).expect("the Gradient option").click();
    h.run_steps(3);
    assert_eq!(param(&draft(h.state(), id).style, stroke, "fillType"), Some(StyleValue::Text("gradient".into())));
    assert!(select_shown(&h, "Style"), "the gradient rows show once Gradient is picked");
    assert!(matches!(previewed(h.state()), Some(FxPaint::Gradient(_))), "the preview strokes with the gradient");
    assert!(committed(h.state()).is_none(), "the document waits for OK");

    ok(h.state_mut(), id);
    let Some(FxPaint::Gradient(g)) = committed(h.state()).map(|stroke| stroke.paint) else { panic!("OK stores a gradient stroke") };
    assert!(g.stops.len() >= 2 && g.stops.first().map(|s| &s.1) != g.stops.last().map(|s| &s.1), "the gradient runs between two colours");
}

/// Done when: a gradient stroke opens on Gradient with its own rows, and an unchanged OK keeps it as it was, its Scale
/// between whole percents included.
#[test]
fn a_gradient_stroke_opens_on_its_rows_and_an_unchanged_ok_keeps_it() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.stroke", gradient_stroke()).unwrap();
    let before = committed(&app).expect("a stroke");
    assert!(matches!(before.paint, FxPaint::Gradient(_)));
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let mut h = harness(app);
    h.run_steps(3);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Fill Type").value().as_deref(), Some("Gradient"));
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Style").value().as_deref(), Some("Reflected"));
    ok(h.state_mut(), id);
    assert_eq!(committed(h.state()), Some(before), "an unchanged OK keeps the gradient stroke");
}

/// Done when: editing one gradient row of a loaded gradient stroke changes that value and keeps the rest of the
/// gradient (its stops, transparency stops and unrounded Scale).
#[test]
fn editing_the_angle_of_a_gradient_stroke_keeps_the_rest_of_its_gradient() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.stroke", gradient_stroke()).unwrap();
    let Some(FxPaint::Gradient(before)) = committed(&app).map(|stroke| stroke.paint) else { panic!("a gradient stroke") };
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "angle", StyleValue::Number(f64::from(before.angle) + 30.0)));
    ok(&mut app, id);
    let Some(FxPaint::Gradient(after)) = committed(&app).map(|stroke| stroke.paint) else { panic!("still a gradient stroke") };
    assert!(after.angle > before.angle, "the edited angle applies");
    assert_eq!((&after.stops, &after.opacity_stops, after.scale), (&before.stops, &before.opacity_stops, before.scale), "the rest is kept");
}

/// Done when: picking Color on a gradient stroke strokes with the colour the Color row shows.
#[test]
fn picking_color_on_a_gradient_stroke_strokes_with_the_shown_colour() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.stroke", gradient_stroke()).unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    edit(&mut app, id, |d| d.set_param(stroke, "fillType", StyleValue::Text("color".into())));
    let Some(StyleValue::Color(shown)) = param(&draft(&app, id).style, stroke, "color") else { panic!("the Color row holds a colour") };
    ok(&mut app, id);
    let Some(FxPaint::Color(color)) = committed(&app).map(|stroke| stroke.paint) else { panic!("OK makes it a colour stroke") };
    let [r, g, b] = color.to_rgb();
    assert!(Srgba::rgb(r, g, b).same_rgb8(shown), "the stroke takes the shown colour");
}

/// A style saved with New Style from a new (colour) stroke keeps a colour stroke: the gradient rows' values stay out.
#[test]
fn a_new_style_from_a_colour_stroke_saves_a_colour_stroke() {
    let mut app = app_with_layer(16);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    save_new_style(&mut app, id, layer);
    let preset = app.session.presets().styles.iter().flat_map(|g| g.items.iter()).find(|st| st.name == "Style").expect("the preset is created");
    assert!(matches!(preset.effects.as_slice(), [Effect::Stroke(StrokeFx { paint: FxPaint::Color(_), .. })]), "{:?}", preset.effects);
}
