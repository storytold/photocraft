//! The Outer Glow and Inner Glow pages' Color or Gradient choice (#14946, #14921): a glow is one colour or a gradient,
//! as the reference application's is. Under the colour swatch the page has the gradient (thumbnail, preset popup and
//! Gradient Editor, as a Gradient Overlay's) and its Method.
//!
//! The choice is the page's own value ([`KEY`]): the glow commands take a colour or stops, not a fill type, so
//! [`command_params`] sends the colour of a Color glow and the gradient of a Gradient one. While Color is chosen the
//! gradient row shows "Color to Transparent", the glow's colour fading out, which the engine stores as that colour.
//!
//! The reference application greys Method while Color is chosen and while the gradient is still the untouched "Color
//! to Transparent". The framework's page can show or hide a row by a value ([`EffectSpec::show_when`]) but has no rule
//! that greys one (storytold/craft-libs#13329), so the row is hidden there instead: [`sync`] keeps a flag
//! ([`METHOD_SHOWN`]) in the instance's values for the rule to read. The flag never leaves the dialog.

use craft::color_ui::gradient::{ColorStop, GradientStops, OpacityStop};
use craft::imaging::layer_style::{ChoiceOption, EffectField, EffectId, EffectKind, EffectSpec, FieldKind, StyleParams, StyleValue};
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::theme::Srgba;
use craft::ui::dialog::DialogId;
use photocraft_doc::Effect;
use photocraft_doc::effects::{FxPaint, Glow};
use serde_json::{Value, json};

use super::gradient_field;
use crate::PhotocraftApp;

/// The page value holding the choice: [`COLOR`] or [`GRADIENT`].
pub(super) const KEY: &str = "fillType";
/// One colour (the `color` parameter).
pub(super) const COLOR: &str = "color";
/// A gradient: `stops`, `opacityStops`, `midpoints`, `method`, `smoothness`.
pub(super) const GRADIENT: &str = "gradient";
/// The page value that shows the Method row: true for a Gradient glow whose gradient is not the untouched "Color to
/// Transparent".
pub(super) const METHOD_SHOWN: &str = "__glowMethod";

/// The gradient's parameters, which a Color glow does not send.
const GRADIENT_ONLY: [&str; 5] = [gradient_field::KEY, gradient_field::OPACITY_KEY, gradient_field::MIDPOINTS_KEY, "method", "smoothness"];

/// Whether `kind` is one of the two glows.
pub(super) fn is_glow(kind: EffectKind) -> bool {
    matches!(kind, EffectKind::OuterGlow | EffectKind::InnerGlow)
}

/// Whether the command names `kind` one of the two glows.
pub(super) fn is_glow_key(kind: &str) -> bool {
    matches!(kind, "outerGlow" | "innerGlow")
}

fn row(key: &'static str, label: &str, kind: FieldKind) -> EffectField {
    EffectField { key: key.into(), label: label.to_string().into(), kind }
}

/// `spec`, a glow's page, with the Color or Gradient radios above the colour swatch and the gradient and its Method
/// under it. Method shows only while [`METHOD_SHOWN`] is true.
pub(super) fn configure(mut spec: EffectSpec) -> EffectSpec {
    let Some(color) = spec.fields.iter().position(|f| f.key == "color") else { return spec };
    let options =
        [(COLOR, tl!("Color")), (GRADIENT, tl!("Gradient"))].map(|(value, label)| ChoiceOption { value: value.into(), label: label.to_string().into() });
    let rows = [row(gradient_field::KEY, tl!("Gradient"), FieldKind::Gradient), row("method", tl!("Method"), FieldKind::GradientMethod)];
    spec.fields.splice(color + 1..color + 1, rows);
    spec.fields.insert(color, row(KEY, tl!("Fill Type"), FieldKind::Radio(options.to_vec().into())));
    spec.show_when("method", METHOD_SHOWN, vec![StyleValue::Bool(true)])
}

/// "Color to Transparent" of `color`: the colour at both ends, fading from opaque to transparent.
fn color_to_transparent(color: Srgba) -> GradientStops {
    GradientStops::with_opacity(vec![ColorStop::new(0.0, color), ColorStop::new(1.0, color)], vec![OpacityStop::new(0.0, 1.0), OpacityStop::new(1.0, 0.0)])
}

/// The gradient rows of `values` as "Color to Transparent" of their `color` (white without one), with the factory
/// Smooth method.
fn fade_values(values: &mut Value) {
    let color = values.get("color").and_then(Value::as_str).and_then(crate::color_picker_ui::parse_hex).unwrap_or([1.0; 3]);
    let fade = color_to_transparent(Srgba::from_rgb_array(color));
    let (stops, opacity) = gradient_field::stops_to_json(&fade);
    values[gradient_field::KEY] = stops;
    values[gradient_field::OPACITY_KEY] = opacity;
    values[gradient_field::MIDPOINTS_KEY] = gradient_field::midpoints_to_json(&fade);
    values["method"] = json!("smooth");
    // Set, not left out: a gradient glow reset to this keeps no Smoothness of its own.
    values["smoothness"] = json!(photocraft_engine::layer_style::DEFAULT_SMOOTHNESS);
}

/// The page's factory values of the choice and the gradient rows, added to the engine's glow defaults in `values`:
/// Color, with "Color to Transparent" of the glow's colour and the Smooth method.
pub(super) fn defaults(values: &mut Value) {
    values[KEY] = json!(COLOR);
    fade_values(values);
}

/// Glow parameters `saved` that name no gradient (a default or a last OK from before the choice existed, or a Color
/// glow's) over the factory values in `values`: the gradient row follows their colour.
pub(super) fn follow_color(values: &mut Value, saved: &Value) {
    if saved.get(gradient_field::KEY).is_none() {
        fade_values(values);
    }
}

/// Reset to Default of a glow to the default `values`: a default that is one colour selects Gradient with "Color to
/// Transparent" of it, as the reference application does (OK then stores the colour). A default that is a gradient
/// stays as it is.
pub(super) fn reset(values: &mut Value) {
    if values.get(KEY).and_then(Value::as_str) != Some(GRADIENT) {
        fade_values(values);
        values[KEY] = json!(GRADIENT);
    }
}

/// The page values of glow `g`'s choice, colour and gradient rows, over the factory values in `values`. A gradient
/// glow shows the editable stops of its recorded method, as a Gradient Overlay's page does, and its first colour on
/// the swatch.
pub(super) fn paint_values(values: &mut Value, g: &Glow) {
    match &g.paint {
        FxPaint::Color(c) => {
            values["color"] = json!(super::hex(c));
            values[KEY] = json!(COLOR);
            fade_values(values);
        }
        FxPaint::Gradient(gradient) => {
            let source = g.interpolation.as_ref();
            let stops = source.map_or(&gradient.stops, |src| &src.stops);
            let opacity = source.filter(|src| !src.opacity_stops.is_empty()).map_or(&gradient.opacity_stops, |src| &src.opacity_stops);
            if let Some(first) = stops.first() {
                values["color"] = json!(super::hex(&first.1));
            }
            // The recorded colour midpoints belong to the source stops; a baked curve has none.
            let shown = gradient_field::with_midpoints(gradient_field::stops_of_doc(stops, opacity), source.map_or(&[][..], |src| &src.midpoints[..]));
            let (stops, opacity) = gradient_field::stops_to_json(&shown);
            values[gradient_field::KEY] = stops;
            values[gradient_field::OPACITY_KEY] = opacity;
            values[gradient_field::MIDPOINTS_KEY] = gradient_field::midpoints_to_json(&shown);
            match source {
                Some(src) => {
                    values["method"] = json!(src.method);
                    values["smoothness"] = json!(src.smoothness);
                }
                None => {
                    // No recorded method (a curve baked on import or by a command): an unchanged OK must not rebuild it.
                    values["method"] = json!("custom");
                    if let Some(o) = values.as_object_mut() {
                        o.remove("smoothness");
                    }
                }
            }
            values[KEY] = json!(GRADIENT);
        }
        // A glow has no pattern paint of its own: the page shows the factory colour and leaves the glow as it is.
        FxPaint::Pattern { .. } => {
            values[KEY] = json!(COLOR);
            fade_values(values);
        }
    }
}

/// Whether the page values `params` choose Gradient.
fn gradient_chosen(params: &StyleParams) -> bool {
    matches!(params.get(KEY), Some(StyleValue::Text(fill)) if fill.as_str() == GRADIENT)
}

/// Whether the glow loaded into the page (its `fx` snapshot) records a transparency midpoint off the middle: the page's
/// gradient shows colour midpoints only, so such a fade looks untouched there while the command keeps it a gradient.
fn opacity_midpoint_moved(params: &StyleParams) -> bool {
    let Some(StyleValue::Other(fx)) = params.get("fx") else { return false };
    let Ok(Effect::OuterGlow(glow) | Effect::InnerGlow(glow)) = serde_json::from_str::<Effect>(fx) else { return false };
    glow.interpolation.is_some_and(|source| source.opacity_midpoints.iter().any(|m| (m - 0.5).abs() > 1e-4))
}

/// The value [`METHOD_SHOWN`] should hold for the page values `params`.
fn method_shown(params: &StyleParams) -> bool {
    let fade = match params.get("color") {
        Some(StyleValue::Color(c)) => Some(color_to_transparent(*c)),
        _ => None,
    };
    let untouched = match (params.get(gradient_field::KEY), &fade) {
        (Some(StyleValue::Gradient(stops)), Some(fade)) => gradient_field::same(stops, fade) && gradient_field::same_midpoints(stops, fade),
        _ => false,
    };
    gradient_chosen(params) && !(untouched && !opacity_midpoint_moved(params))
}

/// The gradient a Color glow's page values `params` stand for, whatever their gradient row holds between two passes:
/// "Color to Transparent" of their colour. `None` for a Gradient glow and for another kind's values (which lack
/// [`METHOD_SHOWN`]).
pub(super) fn color_glow_gradient(params: &StyleParams) -> Option<GradientStops> {
    if gradient_chosen(params) || !params.0.contains_key(METHOD_SHOWN) {
        return None;
    }
    match params.get("color") {
        Some(StyleValue::Color(c)) => Some(color_to_transparent(*c)),
        _ => None,
    }
}

/// `params`, a glow's page values, with [`METHOD_SHOWN`] as they need it.
pub(super) fn flag(params: &mut StyleParams) {
    let shown = method_shown(params);
    params.0.insert(METHOD_SHOWN.into(), StyleValue::Bool(shown));
}

/// Where each glow's gradient and colour in the Layer Style dialog `parent`, as the last pass left them, are kept.
fn seen_id(parent: DialogId) -> egui::Id {
    egui::Id::unique(("photocraft.layerStyle.seenGlowFills", parent.value()))
}

/// Once per pass, after the child dialogs are answered, for every glow of the Layer Style dialog `parent`:
/// - a gradient that reached a Color glow since the last pass (a pick in the preset popup) selects Gradient;
/// - a Color glow's gradient row shows "Color to Transparent" of its colour, so a gradient left behind by a click on
///   the swatch is not kept and the row follows the swatch;
/// - [`METHOD_SHOWN`] follows the choice and the gradient.
pub(super) fn sync(app: &mut PhotocraftApp, parent: DialogId) {
    let ctx = app.ctx().clone();
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(parent) else {
        ctx.data_mut(|d| d.remove_temp::<Vec<(EffectId, GradientStops)>>(seen_id(parent)));
        return;
    };
    let seen = ctx.data(|d| d.get_temp::<Vec<(EffectId, GradientStops)>>(seen_id(parent)));
    let glows: Vec<(EffectId, StyleParams)> = dialog.draft().style.effects.iter().filter(|e| is_glow(e.kind)).map(|e| (e.id, e.params.clone())).collect();
    let mut now = Vec::new();
    for (id, mut params) in glows {
        let draft = dialog.draft_mut();
        let stops = match params.get(gradient_field::KEY) {
            Some(StyleValue::Gradient(stops)) => Some(stops.clone()),
            _ => None,
        };
        let fade = match params.get("color") {
            Some(StyleValue::Color(c)) => Some(color_to_transparent(*c)),
            _ => None,
        };
        if !gradient_chosen(&params) {
            // The first pass only records what the dialog opened with.
            let before = seen.as_ref().and_then(|seen| seen.iter().find(|(seen_id, _)| *seen_id == id)).map(|(_, stops)| stops);
            let is_fade =
                |stops: &GradientStops| fade.as_ref().is_some_and(|fade| gradient_field::same(stops, fade) && gradient_field::same_midpoints(stops, fade));
            // A gradient that only follows a new colour (a style preset applied, values set as a whole) is no pick.
            let picked = before.zip(stops.as_ref()).is_some_and(|(before, stops)| before != stops && !is_fade(stops));
            if picked {
                let chosen = StyleValue::Text(GRADIENT.to_owned());
                params.0.insert(KEY.into(), chosen.clone());
                draft.set_param(id, KEY, chosen);
            } else if let Some(fade) = fade.clone()
                && stops.as_ref().is_none_or(|stops| !is_fade(stops))
            {
                params.0.insert(gradient_field::KEY.into(), StyleValue::Gradient(fade.clone()));
                draft.set_param(id, gradient_field::KEY, StyleValue::Gradient(fade));
            }
        }
        let shown = StyleValue::Bool(method_shown(&params));
        if params.get(METHOD_SHOWN) != Some(&shown) {
            draft.set_param(id, METHOD_SHOWN, shown);
        }
        if let Some(StyleValue::Gradient(stops)) = params.get(gradient_field::KEY) {
            now.push((id, stops.clone()));
        }
    }
    ctx.data_mut(|d| d.insert_temp(seen_id(parent), now));
}

/// The glow instance and parameter a request key (`"{instance id}/{parameter key}"`) of the Layer Style dialog
/// `parent` names; `None` for another kind's or a key with more parts (a gradient's colour stop).
fn glow_field<'k>(app: &PhotocraftApp, parent: DialogId, key: &'k str) -> Option<(EffectId, &'k str)> {
    let (id, field) = key.split_once('/')?;
    let id = EffectId::from_key(id)?;
    let kind = app.framework.dialogs.get_by_id::<HostedLayerStyle>(parent)?.draft().style.effect(id)?.kind;
    (is_glow(kind) && !field.contains('/')).then_some((id, field))
}

/// A click on the page's row `key` selects its choice, as in the reference application: the colour swatch selects
/// Color and the gradient thumbnail Gradient, whatever the picker or editor it opens answers.
pub(super) fn clicked(app: &mut PhotocraftApp, parent: DialogId, key: &str) {
    let Some((id, field)) = glow_field(app, parent, key) else { return };
    let choice = match field {
        "color" => COLOR,
        gradient_field::KEY => GRADIENT,
        _ => return,
    };
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(parent) {
        let chosen = StyleValue::Text(choice.to_owned());
        if dialog.draft().style.effect(id).is_some_and(|e| e.params.get(KEY) != Some(&chosen)) {
            dialog.draft_mut().set_param(id, KEY, chosen);
        }
    }
}

/// The glow command's parameters from the page values `params`: without the page's own values, a Color glow without
/// the gradient's parameters and a Gradient glow without the colour (a colour alone would put the colour glow back).
/// `shown` is what the page showed for a loaded glow: a Color glow's untouched colour is not sent, so the glow keeps
/// its exact colour (and a paint the page does not model).
pub(super) fn command_params(params: &mut Value, shown: Option<&Value>) {
    let gradient = is_gradient(params);
    if gradient {
        // Custom uses the stops as they are and bakes no midpoints, which the command refuses without a method.
        super::drop_custom_midpoints(params);
    }
    let Some(o) = params.as_object_mut() else { return };
    o.remove(KEY);
    o.remove(METHOD_SHOWN);
    if gradient {
        o.remove("color");
    } else {
        for key in GRADIENT_ONLY {
            o.remove(key);
        }
        let loaded_color = shown.filter(|shown| shown.get(KEY).and_then(Value::as_str) == Some(COLOR));
        if loaded_color.is_some_and(|shown| shown.get("color") == o.get("color")) {
            o.remove("color");
        }
    }
}

/// For a loaded Color glow (`shown`: what the page showed) whose page values `params` now choose Gradient: the
/// gradient as a whole when the page changed it, since the glow holds none to edit in place, and no gradient at all
/// while it is still the untouched "Color to Transparent" (the glow keeps its exact colour). Gives whether that was the
/// case; a loaded gradient glow's values are left to the rule for unedited stops.
pub(super) fn chosen_on_a_color_glow(params: &mut Value, shown: &Value) -> bool {
    if !is_gradient(params) || is_gradient(shown) {
        return false;
    }
    let untouched = gradient_field::stops_from_json(params)
        .zip(gradient_field::stops_from_json(shown))
        .is_some_and(|(edited, opened)| gradient_field::same(&edited, &opened) && gradient_field::same_midpoints(&edited, &opened));
    if untouched && let Some(o) = params.as_object_mut() {
        for key in GRADIENT_ONLY {
            o.remove(key);
        }
    }
    true
}

/// Whether the page values `params` (before [`command_params`]) choose Gradient.
pub(super) fn is_gradient(params: &Value) -> bool {
    params.get(KEY).and_then(Value::as_str) == Some(GRADIENT)
}
