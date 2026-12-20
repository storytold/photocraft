//! The Layer Style dialog's control fields beside the framework's own (`page`, `preview`, `name`, `effects`), as
//! docs/control-protocol.md describes them (#26501): `selected` picks a page as `page` does, `p:blendingOptions` edits
//! the Blending Options and `p:<instance id>` an effect's parameters, each in the command grammar the listing shows.
//! Every edit goes through the draft as the dialog's own controls make it, so the preview, OK and the session's
//! remembered settings see a scripted edit like a user's.

use craft::imaging::layer_style::{BlendIf, BlendIfRange, Blending, EffectId, EffectKind, EffectSpec, FieldKind, Knockout};
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::ui::dialog::DialogId;
use serde_json::{Map, Value};

use super::{BLENDING, blending_options_modes, dialog_specs, style_params};
use crate::{PhotocraftApp, color_picker_ui};

/// The prefix of a page's parameter field: `p:blendingOptions`, `p:fx1`.
const PARAMS: &str = "p:";

/// Sets `field` of the open Layer Style dialog `id` to `value` when the field is one this module answers; `None` hands
/// the field to the framework dialog (`page`, `preview`, `name`, the editor asks). A refused value changes nothing.
pub(crate) fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: &Value) -> Option<Result<(), String>> {
    if app.layer_style_target.is_none_or(|(open, ..)| open != id) {
        return None;
    }
    if let Some(page) = field.strip_prefix(PARAMS) {
        return Some(if page == BLENDING { set_blending(app, id, value) } else { set_effect(app, id, page, value) });
    }
    match field {
        "page" | "selected" => select(app, id, value),
        _ => None,
    }
}

/// `page` / `selected` naming an effect kind the layer has no instance of: the new instance starts from the values the
/// menu's page starts from (the remembered and default settings), not the reference defaults the framework would use.
/// Any other page goes to the framework, `selected` under its own name `page`.
fn select(app: &mut PhotocraftApp, id: DialogId, value: &Value) -> Option<Result<(), String>> {
    let kind = value.as_str().and_then(EffectKind::from_key);
    let light = app.session.active().map(|st| st.doc.global_light.angle)?;
    if let Some(kind) = kind
        && draft(app, id).is_some_and(|d| d.style.instances(kind).next().is_none())
    {
        let defaults = dialog_specs(app, light).into_iter().find(|spec| spec.kind == kind).map(|spec| spec.defaults);
        let defaults = defaults.unwrap_or_else(|| EffectSpec::photoshop(kind).defaults);
        let dialog = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id)?;
        dialog.draft_mut().add_instance(kind, &defaults);
        return Some(Ok(()));
    }
    let ctx = app.ctx().clone();
    Some(app.framework.dialogs.set_json_field(&ctx, id, "page", value.clone()))
}

fn draft(app: &PhotocraftApp, id: DialogId) -> Option<&craft::imaging::layer_style::LayerStyleDraft> {
    app.framework.dialogs.get_by_id::<HostedLayerStyle>(id).map(HostedLayerStyle::draft)
}

fn object<'a>(field: &str, value: &'a Value) -> Result<&'a Map<String, Value>, String> {
    value.as_object().ok_or_else(|| format!("`{field}` takes an object of parameters"))
}

fn number_in(key: &str, v: &Value, min: f64, max: f64) -> Result<f64, String> {
    v.as_f64().filter(|n| (min..=max).contains(n)).ok_or_else(|| format!("`{key}` takes a number from {min} to {max}"))
}

fn flag(key: &str, v: &Value) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| format!("`{key}` takes true or false"))
}

/// `p:<id>`: the parameters of effect instance `page` (`fx1`), with `on` for its check box. Each value is checked against
/// the page's field (a slider's range, a choice's options, a colour); a key the page draws no field for is kept as the
/// command grammar names it, as an imported value is.
fn set_effect(app: &mut PhotocraftApp, id: DialogId, page: &str, value: &Value) -> Result<(), String> {
    let field = format!("{PARAMS}{page}");
    let values = object(&field, value)?;
    let instance = EffectId::from_key(page).and_then(|fx| draft(app, id)?.style.effect(fx).map(|e| (fx, e.kind, e.on)));
    let Some((fx, kind, on)) = instance else { return Err(format!("unknown field `{field}`: no effect instance `{page}`")) };
    let spec = EffectSpec::photoshop(kind);
    let mut turn = None;
    for (key, v) in values {
        match key.as_str() {
            "on" => turn = Some(flag(key, v)?),
            "fx" => return Err("`fx` is the effect the dialog loaded; it is read only".into()),
            _ => check(&spec, key, v)?,
        }
    }
    let params: Map<String, Value> = values.iter().filter(|(key, _)| *key != "on").map(|(k, v)| (k.clone(), v.clone())).collect();
    let typed = style_params(kind, &Value::Object(params), None);
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id) else { return Err("the Layer Style dialog is closed".into()) };
    let d = dialog.draft_mut();
    for (key, v) in typed.0 {
        d.set_param(fx, &key, v);
    }
    if turn.is_some_and(|turn| turn != on) {
        d.toggle(fx);
    }
    Ok(())
}

/// Refuses a value the page's field `key` would never hold.
fn check(spec: &EffectSpec, key: &str, v: &Value) -> Result<(), String> {
    let Some(field) = spec.field(key) else { return Ok(()) };
    match &field.kind {
        FieldKind::Slider { min, max, .. } | FieldKind::AngleRange { min, max, .. } => number_in(key, v, *min, *max).map(drop),
        FieldKind::Angle | FieldKind::GradientAngle { .. } => number_in(key, v, -180.0, 180.0).map(drop),
        FieldKind::Check => flag(key, v).map(drop),
        FieldKind::Color => v.as_str().and_then(color_picker_ui::parse_hex).map(drop).ok_or_else(|| format!("`{key}` takes a colour as \"#rrggbb\"")),
        FieldKind::Choice(options) | FieldKind::Radio(options) => {
            let names = || options.iter().map(|o| o.value.as_ref()).collect::<Vec<_>>().join(", ");
            v.as_str().filter(|s| options.iter().any(|o| o.value == *s)).map(drop).ok_or_else(|| format!("`{key}` takes one of {}", names()))
        }
        _ => Ok(()),
    }
}

/// `p:blendingOptions`: the Blending Options page's values, by the names `layer.layerStyle.blendingOptions` takes
/// (`blend`, `opacity`, `fillOpacity`, `channels`, `knockout`, the advanced checks and `blendIf`).
fn set_blending(app: &mut PhotocraftApp, id: DialogId, value: &Value) -> Result<(), String> {
    let field = format!("{PARAMS}{BLENDING}");
    let values = object(&field, value)?;
    let Some((.., layer)) = app.layer_style_target else { return Err("the Layer Style dialog is closed".into()) };
    let modes = app.session.active().and_then(|st| st.doc.layer(layer)).map(blending_options_modes).unwrap_or_default();
    let Some(current) = draft(app, id).map(|d| d.style.blending.clone()) else { return Err("the Layer Style dialog is closed".into()) };
    let mut b = current.clone();
    for (key, v) in values {
        match key.as_str() {
            "blend" => {
                let named = v.as_str().and_then(|name| modes.iter().filter_map(|m| m.value()).find(|mode| mode.eq_ignore_ascii_case(name)));
                b.blend = named.cloned().ok_or_else(|| format!("`blend` takes a blend mode the page lists, not {v}"))?;
            }
            "opacity" => b.opacity = number_in(key, v, 0.0, 100.0)? as f32,
            "fillOpacity" => b.fill_opacity = number_in(key, v, 0.0, 100.0)? as f32,
            "channels" => {
                let on: Option<Vec<bool>> = v.as_array().and_then(|list| list.iter().map(Value::as_bool).collect());
                b.channels = on
                    .filter(|on| on.len() == current.channels.len())
                    .ok_or_else(|| format!("`channels` takes {} true/false values", current.channels.len()))?;
            }
            "knockout" => {
                b.knockout = match v.as_str() {
                    Some("none") => Knockout::None,
                    Some("shallow") => Knockout::Shallow,
                    Some("deep") => Knockout::Deep,
                    _ => return Err("`knockout` takes none, shallow or deep".into()),
                }
            }
            "blendInteriorEffectsAsGroup" => b.blend_interior_effects_as_group = flag(key, v)?,
            "blendClippedLayersAsGroup" => b.blend_clipped_layers_as_group = flag(key, v)?,
            "transparencyShapesLayer" => b.transparency_shapes_layer = flag(key, v)?,
            "layerMaskHidesEffects" => b.layer_mask_hides_effects = flag(key, v)?,
            "vectorMaskHidesEffects" => b.vector_mask_hides_effects = flag(key, v)?,
            "blendIf" => set_blend_if(&mut b, v)?,
            _ => return Err(format!("`{field}` has no value `{key}`")),
        }
    }
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id) else { return Err("the Layer Style dialog is closed".into()) };
    dialog.draft_mut().style.blending = b;
    Ok(())
}

/// `blendIf`: entries `{channel, thisLayer, underlying}` (four 0-255 values each), replacing the page's entry of the
/// same channel.
fn set_blend_if(b: &mut Blending, v: &Value) -> Result<(), String> {
    let refused = || "`blendIf` takes entries {channel, thisLayer, underlying} of a listed channel, four 0-255 values each".to_string();
    let range = |v: &Value| -> Option<BlendIfRange> {
        let values: Vec<u8> = v.as_array()?.iter().map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Option<_>>()?;
        Some(BlendIfRange::ordered(values.try_into().ok()?))
    };
    for entry in v.as_array().ok_or_else(refused)? {
        let channel = entry.get("channel").and_then(Value::as_u64).ok_or_else(refused)?;
        let slot = b.blend_if.iter_mut().find(|e| e.channel as u64 == channel).ok_or_else(refused)?;
        let this_layer = entry.get("thisLayer").map_or(Some(slot.this_layer), range).ok_or_else(refused)?;
        let underlying = entry.get("underlying").map_or(Some(slot.underlying), range).ok_or_else(refused)?;
        *slot = BlendIf { channel: slot.channel, this_layer, underlying };
    }
    Ok(())
}
