//! The Layer Style dialog's control fields beside the framework's own (`page`, `preview`, `name`, `effects`), as
//! docs/control-protocol.md describes them (#26501): `selected` picks a page as `page` does, `p:blendingOptions` edits
//! the Blending Options and `p:<instance id>` an effect's parameters, each in the command grammar the listing shows.
//! Every edit goes through the draft as the dialog's own controls make it, so the preview, OK and the session's
//! remembered settings see a scripted edit like a user's.

use craft::imaging::layer_style::{BlendIf, BlendIfRange, Blending, EffectId, EffectKind, EffectSpec, FieldKind, Knockout, StyleParams, StyleValue};
use craft::imaging::ui::layer_style::HostedLayerStyle;
use craft::ui::contract::Entry;
use craft::ui::dialog::DialogId;
use serde_json::{Map, Value};

use super::{
    BLENDING, PATTERN_OVERLAY_AT_LOAD, RECALLED_PATTERN, blend_modes, blending_options_modes, contour, dialog_specs, gradient_field, point, style_params,
};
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
/// the field of the page the dialog draws (a slider's range, a choice's options, a colour, a blend mode the page lists);
/// a key the page draws no field for is taken only when the instance holds it, as an imported value is.
fn set_effect(app: &mut PhotocraftApp, id: DialogId, page: &str, value: &Value) -> Result<(), String> {
    let field = format!("{PARAMS}{page}");
    let values = object(&field, value)?;
    let instance = EffectId::from_key(page).and_then(|fx| draft(app, id)?.style.effect(fx).map(|e| (fx, e.kind, e.on, e.params.clone())));
    let Some((fx, kind, on, held)) = instance else { return Err(format!("unknown field `{field}`: no effect instance `{page}`")) };
    let Some((.., layer)) = app.layer_style_target else { return Err("the Layer Style dialog is closed".into()) };
    let state = app.session.active();
    let light = state.map_or(0.0, |st| st.doc.global_light.angle);
    let modes = state.and_then(|st| st.doc.layer(layer)).map(blend_modes).unwrap_or_default();
    // The page as the dialog draws it: PhotoCraft's ranges and rows over the base tables (#14893, #16766).
    let spec = dialog_specs(app, light).into_iter().find(|spec| spec.kind == kind).unwrap_or_else(|| EffectSpec::photoshop(kind));
    let mut turn = None;
    let mut params = Map::new();
    for (key, v) in values {
        match key.as_str() {
            "on" => turn = Some(flag(key, v)?),
            "fx" => return Err("`fx` is the effect the dialog loaded; it is read only".into()),
            PATTERN_OVERLAY_AT_LOAD | RECALLED_PATTERN => return Err(format!("`{field}` has no value `{key}`")),
            "enabled" => return Err(format!("`{field}` sets the effect's check box as `on`, not `enabled`")),
            _ => {
                let checked = check(&spec, &modes, &held, key, v).map_err(|refused| refused.unwrap_or_else(|| format!("`{field}` has no value `{key}`")))?;
                params.insert(key.clone(), checked);
            }
        }
    }
    gradient(&held, &mut params)?;
    // The check box and Use Global Light before the rest, as a user ticks them before turning the dial: an angle in the
    // same request moves the shared light only when the instance is lit after the request.
    let mut typed: Vec<_> = style_params(kind, &Value::Object(params), None).0.into_iter().collect();
    typed.sort_by_key(|(key, _)| key != "useGlobalLight");
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id) else { return Err("the Layer Style dialog is closed".into()) };
    let d = dialog.draft_mut();
    if turn.is_some_and(|turn| turn != on) {
        d.toggle(fx);
    }
    for (key, v) in typed {
        d.set_param(fx, &key, v);
    }
    // A pattern chosen here replaces the recalled one, even when a later request names the shown pattern again.
    // Only the instance whose request names a pattern: a remembered pattern that a request left alone stays as typed.
    if values.contains_key("pattern")
        && let Some(effect) = d.style.effects.iter_mut().find(|effect| effect.id == fx)
    {
        super::drop_changed_recalled_pattern(&mut effect.params, false);
    }
    Ok(())
}

/// The value to store for `key` when the page's field (or, without one, the value the instance holds) takes `v`: a
/// blend mode by the page's own name for it, anything else as it came. `Err(None)` for a key the page has no value for.
fn check(spec: &EffectSpec, modes: &[Entry<String>], held: &StyleParams, key: &str, v: &Value) -> Result<Value, Option<String>> {
    let Some(field) = spec.field(key) else {
        let gradient = matches!(spec.field(gradient_field::KEY).map(|f| &f.kind), Some(FieldKind::Gradient));
        let offset = spec.fields.iter().any(|f| matches!(&f.kind, FieldKind::GradientAngle { offset } if offset == key));
        return match held.get(key) {
            // The transparency half of the page's gradient; [`gradient`] checks the pair.
            _ if (key == gradient_field::OPACITY_KEY || key == gradient_field::MIDPOINTS_KEY) && gradient => Ok(v.clone()),
            Some(StyleValue::Point(_)) => point_value(key, v),
            _ if offset => point_value(key, v),
            Some(_) => Ok(v.clone()),
            None => Err(None),
        };
    };
    let ok = |valid: bool, refused: String| if valid { Ok(v.clone()) } else { Err(Some(refused)) };
    match &field.kind {
        FieldKind::Slider { min, max, .. } | FieldKind::AngleRange { min, max, .. } => number_in(key, v, *min, *max).map(|_| v.clone()).map_err(Some),
        FieldKind::Angle | FieldKind::GradientAngle { .. } => number_in(key, v, -180.0, 180.0).map(|_| v.clone()).map_err(Some),
        FieldKind::Check => flag(key, v).map(|_| v.clone()).map_err(Some),
        FieldKind::Color => ok(v.as_str().and_then(color_picker_ui::parse_hex).is_some(), format!("`{key}` takes a colour as \"#rrggbb\"")),
        FieldKind::Choice(options) | FieldKind::Radio(options) => {
            let names = options.iter().map(|o| o.value.as_ref()).collect::<Vec<_>>().join(", ");
            ok(v.as_str().is_some_and(|s| options.iter().any(|o| o.value == *s)), format!("`{key}` takes one of {names}"))
        }
        FieldKind::Blend => {
            // The page's list, or the mode the instance holds already (an imported one the list shows as it is).
            let own = match held.get(key) {
                Some(StyleValue::Text(own)) => Some(own),
                _ => None,
            };
            let named = v.as_str().and_then(|name| modes.iter().filter_map(|m| m.value()).chain(own).find(|mode| mode.eq_ignore_ascii_case(name)));
            named.map(|mode| Value::String(mode.clone())).ok_or_else(|| Some(format!("`{key}` takes a blend mode the page lists, not {v}")))
        }
        FieldKind::GradientMethod => {
            // The page's four methods, and Custom while the page offers it: the instance holds none of the four (an
            // imported curve the page keeps until a method is picked).
            const METHODS: [&str; 4] = ["smooth", "perceptual", "linear", "classic"];
            let custom = !matches!(held.get(key), Some(StyleValue::Text(own)) if METHODS.contains(&own.as_str()));
            let valid = v.as_str().is_some_and(|s| METHODS.contains(&s) || (custom && s == "custom"));
            let names = if custom { "smooth, perceptual, linear, classic or custom" } else { "smooth, perceptual, linear or classic" };
            ok(valid, format!("`{key}` takes {names}"))
        }
        // [`gradient`] checks the colour and transparency stops as one gradient.
        FieldKind::Gradient => Ok(v.clone()),
        // A pattern by its id or name; empty picks the list's first pattern.
        FieldKind::Pattern => ok(v.is_string(), format!("`{key}` takes a pattern's name or id")),
        FieldKind::Contour { .. } => ok(contour::from_param(v).is_some(), format!("`{key}` takes a contour preset's name or a curve")),
        FieldKind::Group | FieldKind::Heading => Err(Some(format!("`{key}` is a group title, not a value"))),
        _ => Ok(v.clone()),
    }
}

fn point_value(key: &str, v: &Value) -> Result<Value, Option<String>> {
    point(v).map(|_| v.clone()).ok_or_else(|| Some(format!("`{key}` takes a point [x, y]")))
}

/// `stops`, `opacityStops` and `midpoints` are the parts of one gradient: a request with one of them keeps the other
/// parts the instance holds, and the gradient is refused unless every entry is a stop, with two colour stops or more
/// and no transparency stops or two or more, each at a location from 0 to 1 and an opacity from 0 to 100 (the parser
/// would clamp one outside). `midpoints` takes one number from 0.05 to 0.95 per segment between the colour stops;
/// without them in the request, the instance's own stay when the colour stops keep their count, and new stops of
/// another count start every segment halfway, as the command does.
fn gradient(held: &StyleParams, params: &mut Map<String, Value>) -> Result<(), String> {
    let (key, opacity_key) = (gradient_field::KEY, gradient_field::OPACITY_KEY);
    let midpoints_key = gradient_field::MIDPOINTS_KEY;
    let (stops, opacity, midpoints) = (params.get(key).cloned(), params.get(opacity_key).cloned(), params.get(midpoints_key).cloned());
    if stops.is_none() && opacity.is_none() && midpoints.is_none() {
        return Ok(());
    }
    let held_gradient = match held.get(key) {
        Some(StyleValue::Gradient(g)) => Some(g),
        _ => None,
    };
    let current = held_gradient.map(gradient_field::stops_to_json);
    let refused =
        || format!("`{key}` takes [[position, \"#rrggbb\"], …], two stops or more, and `{opacity_key}` [[position, opacity %], …], none or two or more");
    let stops = stops.or_else(|| current.as_ref().map(|(stops, _)| stops.clone())).ok_or_else(refused)?;
    let opacity = opacity.or_else(|| current.map(|(_, opacity)| opacity)).unwrap_or_else(|| Value::Array(Vec::new()));
    let mut pair: Map<String, Value> = [(key.to_string(), stops.clone()), (opacity_key.to_string(), opacity.clone())].into_iter().collect();
    let segments = stops.as_array().map_or(0, |list| list.len().saturating_sub(1));
    match midpoints {
        Some(midpoints) => {
            let refused = || format!("`{midpoints_key}` takes {segments} numbers from 0.05 to 0.95, one per segment between the colour stops");
            let in_range =
                midpoints.as_array().is_some_and(|list| list.len() == segments && list.iter().all(|m| m.as_f64().is_some_and(|m| (0.05..=0.95).contains(&m))));
            if !in_range {
                return Err(refused());
            }
            pair.insert(midpoints_key.to_string(), midpoints);
        }
        // The instance's own midpoints stay while the colour stops keep their count.
        None => {
            if let Some(g) = held_gradient.filter(|g| Some(g.color.len()) == stops.as_array().map(Vec::len)) {
                pair.insert(midpoints_key.to_string(), gradient_field::midpoints_to_json(g));
            }
        }
    }
    let len = |v: &Value| v.as_array().map(Vec::len);
    let within = |n: Option<&Value>, max: f64| n.and_then(Value::as_f64).is_some_and(|n| (0.0..=max).contains(&n));
    let located = |list: &Value| list.as_array().is_some_and(|list| list.iter().all(|stop| within(stop.get(0), 1.0)));
    let opaque = opacity.as_array().is_some_and(|list| list.iter().all(|stop| within(stop.get(1), 100.0)));
    let whole = located(&stops)
        && located(&opacity)
        && opaque
        && gradient_field::stops_from_json(&Value::Object(pair.clone()))
            .is_some_and(|g| len(&stops) == Some(g.color.len()) && len(&opacity) == Some(g.opacity.len()));
    if !whole {
        return Err(refused());
    }
    params.extend(pair);
    Ok(())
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
