//! The measured Scale Effects event, the Make-from-layer-effects form and the Layer Style
//! dialog's Set of a layer's effects.
use super::descriptors::{PCT, class, class_ref, desc, enm, get_ref, jstr, layer_ref, layer_target, pct, ref_class};
use super::fields::{Mapped, step};
use super::tables::blend_ps;
use super::{D, Descriptor, Id, ReferenceItem, Value, json};

const SCALE: &str = "layer.layerStyle.scaleEffects";
pub(super) const CREATE: &str = "layer.layerStyle.createLayer";
const SOURCE: &str = "_atnLayerStyleDescriptor";

/// Only documented keys, once each: unknown or repeated settings cannot be discarded.
fn keys(d: &Descriptor, expected: &[&str]) -> bool {
    d.items.len() == expected.len() && expected.iter().all(|key| d.items.iter().filter(|(k, _)| k.is(key)).count() == 1)
}

/// The dialog records whole percentages; native fractional/clamped values are not guessed.
fn whole_percent(value: f64) -> bool {
    value.is_finite() && (1.0..=1000.0).contains(&value) && value.fract() == 0.0
}

/// The native Create Layers operation has only the measured implicit active-layer target.
fn create_descriptor() -> Descriptor {
    desc("null").with("null", class_ref("Lyr ")).with(
        "Usng",
        D::Reference(vec![
            ReferenceItem::Property { class: class("Prpr"), key: Id::new("Lefx") },
            ReferenceItem::Enumerated { class: class("Lyr "), type_id: Id::new("Ordn"), value: Id::new("Trgt") },
        ]),
    )
}

/// Parse the exact recorded values and reference chain, keeping unsupported forms complete.
fn parameters(id: &str, d: &Descriptor) -> Option<Value> {
    if id == SCALE {
        if !keys(d, &["Scl "]) {
            return None;
        }
        let D::UnitFloat { unit, value } = d.get("Scl ")? else { return None };
        return (*unit == PCT && whole_percent(*value)).then(|| json!({"scale":value}));
    }
    if id != CREATE || !keys(d, &["null", "Usng"]) {
        return None;
    }
    let [ReferenceItem::Class(layer)] = get_ref(d, "null")? else { return None };
    let [ReferenceItem::Property { class: property, key }, ReferenceItem::Enumerated { class: target, type_id, value }] = get_ref(d, "Usng")? else {
        return None;
    };
    (layer.class_id.is("Lyr ") && property.class_id.is("Prpr") && key.is("Lefx") && target.class_id.is("Lyr ") && type_id.is("Ordn") && value.is("Trgt"))
        .then(|| json!({}))
}

/// Build supported native values explicitly; an absent scale uses the native default of 100.
fn descriptor(id: &str, p: &Value) -> Option<Descriptor> {
    let object = p.as_object()?;
    if object.keys().any(|key| key != SOURCE && !(id == SCALE && key == "scale")) {
        return None;
    }
    match id {
        SCALE => {
            let value = match p.get("scale") {
                None => 100.0,
                Some(v) => v.as_f64()?,
            };
            whole_percent(value).then(|| desc("null").with("Scl ", pct(value)))
        }
        CREATE => Some(create_descriptor()),
        _ => None,
    }
}

/// Preserve wire identity/order while unchanged, without making it a native option.
fn from(id: &str, d: &Descriptor) -> Mapped {
    let Some(mut p) = parameters(id, d) else { return Mapped::Unsupported { harmless: false } };
    if descriptor(id, &p).as_ref() != Some(d) {
        p[SOURCE] = photocraft_paint::tile::b64_encode(&d.to_bytes()).into();
    }
    step(id, p)
}

/// Import Scale Effects only when the whole recorded percentage is represented.
pub(super) fn scale_from(d: &Descriptor) -> Mapped {
    from(SCALE, d)
}

/// Find typed effects references in parsed values; opaque data and class names are not references.
fn has_style_reference(value: &D) -> bool {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            D::Reference(parts) if parts.iter().any(|part| matches!(part, ReferenceItem::Property { key, .. } if key.is("Lefx"))) => {
                return true;
            }
            D::Reference(_) => {}
            D::Descriptor(d) | D::GlobalObject(d) => pending.extend(d.items.iter().map(|(_, value)| value)),
            D::List(values) => pending.extend(values),
            D::ObjectArray(array) => pending.extend(array.body.items.iter().map(|(_, value)| value)),
            _ => {}
        }
    }
    false
}

/// Intercept layer-style Make intent before generic Make can turn it into a blank layer.
pub(super) fn create_from_descriptor(d: &Descriptor) -> Option<Mapped> {
    let layer_make = get_ref(d, "null").and_then(ref_class).as_deref() == Some("Lyr");
    let style_intent = d.items.iter().any(|(item_key, value)| {
        // Deep inspection belongs to Layer Make; other Make classes retain direct-reference handling.
        let style_reference = (layer_make || matches!(value, D::Reference(_))) && has_style_reference(value);
        if item_key.is("Usng") {
            // A layer Make may omit Usng, or use the ordinary layer-options object. Other
            // shapes must not be discarded as if they were an empty layer-options object.
            style_reference || (layer_make && !matches!(value, D::Descriptor(u) if u.class_id.is("Lyr ")))
        } else {
            // A miskeyed effects reference is still style intent, not an ordinary blank layer.
            layer_make && style_reference
        }
    });
    style_intent.then(|| from(CREATE, d))
}

/// Validate preserved data before fallback; supported edits export their current canonical values.
pub(super) fn style_to(id: &str, p: &Value) -> Option<Descriptor> {
    let canonical = descriptor(id, p)?;
    if p.get(SOURCE).is_none() {
        return Some(canonical);
    }
    let source = Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(jstr(p, SOURCE)?)?).ok()?;
    let original = descriptor(id, &parameters(id, &source)?)?;
    Some(if original == canonical { source } else { canonical })
}

// ------------------------------------------------------------------ Set Layer Styles

/// The Layer Style dialog's OK (#17071): one `layer.layerStyle.replace` step, which Photoshop
/// records as a Set of the layer's effects (`setd` of `Lefx` on the layer, To: the whole effects
/// descriptor, as a PSD's `lfx2` holds it).
pub(super) const REPLACE: &str = "layer.layerStyle.replace";

/// `[Lefx of <layer>]`: the effects property of the layer `layer` names (`p`'s `layer`).
fn effects_ref(p: &Value) -> Option<D> {
    let D::Reference(layer) = layer_ref(p)? else { return None };
    let mut r = vec![ReferenceItem::Property { class: class("Prpr"), key: Id::new("Lefx") }];
    r.extend(layer);
    Some(D::Reference(r))
}

/// The `setd` of the layer's effects that `layer.layerStyle.replace` plays. A changed global
/// light is a document setting Photoshop records on its own: such a step stays unexported.
/// A loaded step saves back as the descriptor it was loaded from while its effects are
/// unchanged, so what the effects reader doesn't model survives a load and save.
pub(super) fn replace_to(p: &Value) -> Option<Descriptor> {
    let canonical = replace_descriptor(p)?;
    let Some(source) = p.get(REPLACE_SOURCE) else { return Some(canonical) };
    let source = Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(source.as_str()?)?).ok()?;
    let Mapped::Steps(loaded) = replace_from(&source) else { return Some(canonical) };
    let original = loaded.first().and_then(|(_, p)| replace_descriptor(p));
    Some(if original.as_ref() == Some(&canonical) { source } else { canonical })
}

/// The hidden param that keeps a loaded Set of a layer's effects as it was recorded.
const REPLACE_SOURCE: &str = "_atnLayerStyleSet";

fn replace_descriptor(p: &Value) -> Option<Descriptor> {
    let object = p.as_object()?;
    if object.keys().any(|k| !matches!(k.as_str(), "layer" | "effects" | "blendingOptions" | REPLACE_SOURCE)) {
        return None;
    }
    let entries = p.get("effects")?.as_array()?;
    let effects = entries.iter().map(|e| crate::layer_style::entry_effect(e).ok()).collect::<Option<Vec<_>>>()?;
    let mut fx = photocraft_io::effects_map::effects_descriptor(true, &effects);
    // Two of a kind with no list key (Outer Glow, Inner Glow, Bevel, Satin, Pattern Overlay)
    // would save as one: refuse rather than play back fewer effects.
    if photocraft_io::effects_map::effects_from_descriptor(&fx).1.len() != effects.len() {
        return None;
    }
    fx.class_id = Id::new("Lefx");
    Some(desc("null").with("null", effects_ref(p)?).with("T   ", D::Descriptor(fx)))
}

/// The dialog's Blending Options values, which `layer.layerStyle.replace` carries whole, as a
/// `set` of the layer: opacity, fill, mode and (on the target layer) the Advanced checkboxes,
/// each as the step carries it. `Some(None)`: the step carries none of them, nothing to write.
/// `None`: a changed value the `set` has no key for (channels, knockout, Blend If, the interior
/// and mask options), so the step stays unexported rather than play back without it.
pub(super) fn replace_blending(p: &Value) -> Option<Option<Descriptor>> {
    let Some(b) = p.get("blendingOptions").filter(|b| !b.is_null()) else { return Some(None) };
    let b = b.as_object()?;
    let full_range = |v: Option<&Value>| v.is_none_or(|v| v.as_array().is_some_and(|a| a.iter().map(Value::as_f64).eq([0.0, 0.0, 255.0, 255.0].map(Some))));
    let named = p.get("layer").is_some_and(|l| !l.is_null());
    let mut t = desc("Lyr ");
    for (key, value) in b {
        let as_default = match key.as_str() {
            "layer" => continue,
            "opacity" | "fillOpacity" => value.as_f64().filter(|v| v.is_finite()).map(|v| v == 100.0),
            "blend" => value.as_str().map(|m| m.eq_ignore_ascii_case("normal")),
            "blendClippedLayersAsGroup" | "transparencyShapesLayer" => value.as_bool(),
            "blendInteriorEffectsAsGroup" | "layerMaskHidesEffects" | "vectorMaskHidesEffects" => value.as_bool().map(|on| !on),
            "knockout" => value.as_str().map(|k| k == "none"),
            // Only a channel listed as false is turned off, so an empty list is the default too. A
            // Blend If entry that isn't an object is not.
            "channels" => value.as_array().map(|c| c.iter().all(|on| on.as_bool() == Some(true))),
            "blendIf" => value.as_array().map(|list| list.iter().all(|e| e.is_object() && full_range(e.get("thisLayer")) && full_range(e.get("underlying")))),
            _ => None,
        }?;
        // The step sets every value it carries, so the ones the `set` has a key for are written
        // also at a new layer's value: an explicit 100 % opacity resets a layer at 60 %.
        t = match key.as_str() {
            "opacity" => t.with("Opct", pct(value.as_f64()?)),
            "fillOpacity" => t.with("fillOpacity", pct(value.as_f64()?)),
            "blend" => t.with("Md  ", enm("BlnM", blend_ps(value.as_str()?)?)),
            // A Set of a named layer loads its opacities and mode, not the Advanced checkboxes.
            "blendClippedLayersAsGroup" | "transparencyShapesLayer" if named && !as_default => return None,
            "blendClippedLayersAsGroup" | "transparencyShapesLayer" if named => continue,
            "blendClippedLayersAsGroup" => t.with("blendClipped", D::Boolean(value.as_bool()?)),
            "transparencyShapesLayer" => t.with("transparencyShapesLayer", D::Boolean(value.as_bool()?)),
            _ if as_default => continue,
            _ => return None,
        };
    }
    if t.items.is_empty() {
        return Some(None);
    }
    let layer = layer_ref(p)?;
    Some(Some(desc("null").with("null", layer).with("T   ", D::Descriptor(t))))
}

/// A `setd` of a layer's `Lefx`: `layer.layerStyle.replace` with each effect as its snapshot.
/// A key the effects reader doesn't know stays a kept step rather than be dropped.
pub(super) fn replace_from(d: &Descriptor) -> Mapped {
    let unsupported = Mapped::Unsupported { harmless: false };
    let Some([ReferenceItem::Property { class: property, key }, layer @ ..]) = get_ref(d, "null") else { return unsupported };
    // One reference to a layer: `Trgt` of a channel is not the active layer.
    if layer.len() != 1 || ref_class(layer).as_deref() != Some("Lyr") {
        return unsupported;
    }
    let Some(mut p) = layer_target(layer).filter(|_| property.class_id.is("Prpr") && key.is("Lefx")) else { return unsupported };
    let Some(D::Descriptor(fx)) = d.get("T   ") else { return unsupported };
    if !keys(d, &["null", "T   "]) || fx.items.iter().any(|(k, _)| !photocraft_io::effects_map::is_known_effects_key(k.as_bytes())) {
        return unsupported;
    }
    // The step plays the effects as they are, on the layer's own master switch: a Set that scales
    // them or turns the switch off stays a kept step rather than play differently.
    let scaled = fx.get("Scl ").is_some_and(|v| !matches!(v, D::UnitFloat { unit, value } if *unit == PCT && *value == 100.0));
    if scaled || matches!(fx.get("masterFXSwitch"), Some(v) if *v != D::Boolean(true)) {
        return unsupported;
    }
    // Every effect key must read back as its effects, or the step would play fewer (a malformed
    // one would clear the layer's style), and no more than the step may play.
    let mut expected = 0usize;
    for (k, v) in &fx.items {
        if matches!(k.as_bytes(), b"masterFXSwitch" | b"Scl " | b"numModifyingFX") {
            continue;
        }
        expected = expected.saturating_add(match v {
            D::Descriptor(_) => 1,
            D::List(list) if list.iter().all(|e| matches!(e, D::Descriptor(_))) => list.len(),
            _ => return unsupported,
        });
    }
    let (_, effects) = photocraft_io::effects_map::effects_from_descriptor(fx);
    if effects.len() != expected || effects.len() > crate::layer_style::MAX_EFFECTS {
        return unsupported;
    }
    let mut entries = Vec::with_capacity(effects.len());
    for e in &effects {
        let Ok(snapshot) = serde_json::to_value(e) else { return unsupported };
        entries.push(json!({"kind": crate::layer_style::kind_of(e), "fx": snapshot, "params": {}}));
    }
    p.insert("effects".into(), Value::Array(entries));
    let mut p = Value::Object(p);
    if replace_descriptor(&p).as_ref() != Some(d) {
        p[REPLACE_SOURCE] = photocraft_paint::tile::b64_encode(&d.to_bytes()).into();
    }
    step(REPLACE, p)
}
