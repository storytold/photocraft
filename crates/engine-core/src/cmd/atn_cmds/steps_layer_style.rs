//! The measured Scale Effects event, the Make-from-layer-effects form and the Layer Style
//! dialog's Set of a layer's effects.
use super::descriptors::{PCT, class, class_ref, desc, enm, get_ref, jstr, layer_ref, pct, ref_class};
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

/// The Layer Style dialog's OK, recorded as a Set of a layer's effects (#9805).
pub(super) const REPLACE: &str = "layer.layerStyle.replace";
/// The loaded Set, kept so an unchanged step saves back as it was recorded.
const EFFECTS_SOURCE: &str = crate::layer_style::RECORDED_SET;
/// The most effects one `layer.layerStyle.replace` plays.
const MAX_EFFECTS: usize = 256;
/// The step's master switch param, set from the recorded `masterFXSwitch`.
const VISIBLE: &str = "effectsVisible";

/// How many effects an effects descriptor holds, counted the way the effects reader picks
/// them (a kind's list key wins over its single key; an effect marked not present is none).
/// `None` when a key the reader does not know, a repeated key or an effect that is not a
/// descriptor would be dropped on play.
fn recorded_effect_count(fx: &Descriptor) -> Option<usize> {
    let mut seen = std::collections::BTreeSet::new();
    for (key, _) in &fx.items {
        let bytes = key.as_bytes();
        if !photocraft_io::effects_map::is_known_effects_key(bytes) || !seen.insert(bytes.to_vec()) {
            return None;
        }
    }
    let present = |v: &D| match v {
        D::Descriptor(e) => Some(!matches!(e.get("present"), Some(D::Boolean(false)))),
        _ => None,
    };
    let mut count = 0;
    for (key, value) in &fx.items {
        let bytes = key.as_bytes();
        if matches!(bytes, b"masterFXSwitch" | b"Scl " | b"numModifyingFX") {
            continue;
        }
        if bytes.ends_with(b"Multi") {
            let D::List(items) = value else { return None };
            for item in items {
                count += usize::from(present(item)?);
            }
            continue;
        }
        match effect_list_of(bytes).and_then(|list| fx.get(list)) {
            // A single key beside its kind's list is not one more effect: the reader takes the
            // list, so a present one beside a list with no present entry would be dropped.
            Some(D::List(items)) => {
                if present(value)? && !items.iter().any(|item| present(item) == Some(true)) {
                    return None;
                }
            }
            _ => count += usize::from(present(value)?),
        }
    }
    Some(count)
}

/// The list key of a kind that a layer can hold several of.
fn effect_list_of(single: &[u8]) -> Option<&'static str> {
    Some(match single {
        b"DrSh" => "dropShadowMulti",
        b"IrSh" => "innerShadowMulti",
        b"SoFi" => "solidFillMulti",
        b"GrFl" => "gradientFillMulti",
        b"FrFX" => "frameFXMulti",
        _ => return None,
    })
}

/// The gradient descriptor of the effect under `key` when it paints with a gradient.
fn painted_gradient<'a>(key: &[u8], effect: &'a D) -> Option<&'a Descriptor> {
    let D::Descriptor(e) = effect else { return None };
    let is = |v: Option<&D>, id: &str| matches!(v, Some(D::Enumerated { value, .. }) if value.is(id));
    let paints_gradient = match key {
        b"GrFl" | b"gradientFillMulti" | b"OrGl" | b"IrGl" => true,
        b"FrFX" | b"frameFXMulti" => is(e.get("PntT"), "GrFl"),
        _ => false,
    };
    match e.get("Grad") {
        Some(D::Descriptor(g)) if paints_gradient => Some(g),
        _ => None,
    }
}

/// Whether the effect under `key` paints with a noise gradient: such a gradient has no colour
/// stops, so the effects reader puts a black-to-white ramp in its place and the step would play
/// a different effect than the one recorded.
fn noise_gradient(key: &[u8], effect: &D) -> bool {
    painted_gradient(key, effect).is_some_and(|g| matches!(g.get("GrdF"), Some(D::Enumerated { value, .. }) if value.is("ClNs")))
}

/// Whether `value` is a colour the effects reader can read.
fn readable_color(value: &D) -> bool {
    match value {
        D::Descriptor(c) | D::GlobalObject(c) => photocraft_io::blocks::color_from_desc(c).is_some(),
        _ => false,
    }
}

/// Whether the effect under `key` paints with a gradient that has a colour stop without a
/// readable colour (a Foreground or Background colour stop carries none): the effects reader
/// drops such a stop, and a gradient left with none is replaced by a black-to-white ramp.
fn gradient_without_colors(key: &[u8], effect: &D) -> bool {
    let Some(g) = painted_gradient(key, effect) else { return false };
    let Some(D::List(stops)) = g.get("Clrs") else { return false };
    stops.iter().any(|stop| matches!(stop, D::Descriptor(s) if !s.get("Clr ").is_some_and(readable_color)))
}

/// Whether the effect under `key` has a colour it uses that is present but cannot be read: the
/// effects reader then paints it black (a bevel's highlight, white).
fn unreadable_color(key: &[u8], effect: &D) -> bool {
    let D::Descriptor(e) = effect else { return false };
    let is = |v: Option<&D>, id: &str| matches!(v, Some(D::Enumerated { value, .. }) if value.is(id));
    let used: &[&str] = match key {
        b"DrSh" | b"dropShadowMulti" | b"IrSh" | b"innerShadowMulti" | b"SoFi" | b"solidFillMulti" | b"ChFX" => &["Clr "],
        b"OrGl" | b"IrGl" if e.get("Grad").is_none() => &["Clr "],
        b"FrFX" | b"frameFXMulti" if !is(e.get("PntT"), "GrFl") && !is(e.get("PntT"), "Ptrn") => &["Clr "],
        b"ebbl" => &["hglC", "sdwC"],
        _ => &[],
    };
    used.iter().any(|k| e.get(k).is_some_and(|c| !readable_color(c)))
}

/// The effects a recorded `Lefx` plays, each as a `layer.layerStyle.replace` entry carrying the
/// whole effect as its snapshot. `None` for what the step could not play as recorded: a scale
/// other than 100 %, the master switch off, a noise gradient, a gradient colour stop or an
/// effect colour the reader cannot read, a number it cannot hold, or anything the effects reader
/// would drop.
fn effects_entries(fx: &Descriptor) -> Option<Vec<Value>> {
    if let Some(scale) = fx.get("Scl ") {
        let D::UnitFloat { unit, value } = scale else { return None };
        if *unit != PCT || *value != 100.0 {
            return None;
        }
    }
    if !matches!(fx.get("masterFXSwitch"), None | Some(D::Boolean(true))) {
        return None;
    }
    let count = recorded_effect_count(fx)?;
    // Only the entries the reader reads: not one marked not present, nor a single key beside
    // its kind's list.
    let read = |e: &D| !matches!(e, D::Descriptor(d) if matches!(d.get("present"), Some(D::Boolean(false))));
    let listed = |single: &[u8]| effect_list_of(single).is_some_and(|list| fx.get(list).is_some());
    let differs = |key: &[u8], e: &D| noise_gradient(key, e) || gradient_without_colors(key, e) || unreadable_color(key, e);
    if fx.items.iter().any(|(key, value)| match value {
        D::List(items) => items.iter().any(|item| read(item) && differs(key.as_bytes(), item)),
        _ => !listed(key.as_bytes()) && read(value) && differs(key.as_bytes(), value),
    }) {
        return None;
    }
    let (_, effects) = photocraft_io::effects_map::effects_from_descriptor(fx);
    if effects.len() != count || count > MAX_EFFECTS {
        return None;
    }
    effects
        .iter()
        .map(|e| {
            // A number beyond what an effect holds (an infinite `f32`) would be written as null.
            let snapshot = serde_json::to_value(e).ok()?;
            (serde_json::from_value::<photocraft_doc::Effect>(snapshot.clone()).ok().as_ref() == Some(e))
                .then(|| json!({"kind": crate::layer_style::kind_of(e), "params": {}, "fx": snapshot}))
        })
        .collect()
}

/// The layer part of a `[Prpr Lefx, <layer>]` reference.
fn effects_layer(r: &[ReferenceItem]) -> Option<&[ReferenceItem]> {
    match r {
        [ReferenceItem::Property { class: property, key }, layer] if property.class_id.is("Prpr") && key.is("Lefx") => {
            let layer = std::slice::from_ref(layer);
            (super::descriptors::ref_class(layer).as_deref() == Some("Lyr")).then_some(layer)
        }
        _ => None,
    }
}

/// A Set of a layer's effects (`null` = the layer's `Lefx`, `T` = the effects descriptor), which
/// the reference application records for the Layer Style dialog's OK: it replaces the layer's
/// effects with the recorded ones.
pub(super) fn effects_set_from(d: &Descriptor) -> Mapped {
    let unsupported = Mapped::Unsupported { harmless: false };
    if !keys(d, &["null", "T   "]) {
        return unsupported;
    }
    let Some(mut p) = get_ref(d, "null").and_then(effects_layer).and_then(super::descriptors::layer_target) else { return unsupported };
    let Some(D::Descriptor(fx)) = d.get("T   ") else { return unsupported };
    let Some(entries) = effects_entries(fx) else { return unsupported };
    p.insert("effects".into(), Value::Array(entries));
    // The recorded switch turns the layer's effects on as it plays, also where its "Effects" eye
    // was off; a Set without one leaves the layer's switch alone.
    if let Some(D::Boolean(true)) = fx.get("masterFXSwitch") {
        p.insert(VISIBLE.into(), Value::Bool(true));
    }
    p.insert(EFFECTS_SOURCE.into(), photocraft_paint::tile::b64_encode(&d.to_bytes()).into());
    step(REPLACE, Value::Object(p))
}

/// The effects of a `layer.layerStyle.replace` step that are whole snapshots with no edits on
/// top, as the loader writes them.
fn snapshot_effects(p: &Value) -> Option<Vec<photocraft_doc::Effect>> {
    p.get("effects")?
        .as_array()?
        .iter()
        .map(|entry| {
            let entry = entry.as_object()?;
            if entry.keys().any(|k| !matches!(k.as_str(), "kind" | "params" | "fx")) {
                return None;
            }
            if !matches!(entry.get("params"), None | Some(Value::Null)) && entry.get("params").and_then(Value::as_object).is_none_or(|o| !o.is_empty()) {
                return None;
            }
            let fx: photocraft_doc::Effect = serde_json::from_value(entry.get("fx")?.clone()).ok()?;
            (entry.get("kind").and_then(Value::as_str) == Some(crate::layer_style::kind_of(&fx))).then_some(fx)
        })
        .collect()
}

/// The effects a `layer.layerStyle.replace` step plays, each entry built as the command builds
/// it: the Layer Style dialog's OK sends its page's values on top of each loaded snapshot
/// (#17071).
fn built_effects(p: &Value) -> Option<Vec<photocraft_doc::Effect>> {
    let entries = p.get("effects")?.as_array()?;
    if entries.len() > MAX_EFFECTS {
        return None;
    }
    entries
        .iter()
        .map(|entry| {
            let (fx, params, _) = crate::layer_style::entry_effect(entry).ok()?;
            // A pattern stroke the step names a pattern for, or one with none yet, finds its
            // pattern as it plays (by name, or the Patterns panel's pick): the Set cannot say which.
            let found_on_play = matches!(&fx, photocraft_doc::Effect::Stroke(st) if matches!(&st.paint, photocraft_doc::FxPaint::Pattern { name, id, .. } if crate::pattern_cmds::names_stroke_pattern(&params) || (name.is_empty() && id.is_empty())));
            (!found_on_play).then_some(fx)
        })
        .collect()
}

/// Whether the effects descriptor writes `e` as it plays: a glow's pattern paint is written as a
/// white colour, so it would load back as a different glow.
fn writable(e: &photocraft_doc::Effect) -> bool {
    use photocraft_doc::{Effect, FxPaint};
    !matches!(e, Effect::OuterGlow(g) | Effect::InnerGlow(g) if matches!(g.paint, FxPaint::Pattern { .. }))
}

/// Whether the effects descriptor writer keeps every point of `e`'s contours: it writes at most
/// as many as a PSD holds, so a longer custom contour would play back with fewer points.
fn contours_fit(e: &photocraft_doc::Effect) -> bool {
    use photocraft_doc::{Contour, Effect};
    let fits = |c: &Contour| !matches!(c, Contour::Custom { points, .. } if points.len() > photocraft_io::effects_map::PSD_CONTOUR_POINTS);
    match e {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => fits(&s.contour),
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => fits(&g.contour),
        Effect::Satin(s) => fits(&s.contour),
        Effect::BevelEmboss(b) => fits(&b.gloss_contour) && b.contour.as_ref().is_none_or(|c| fits(&c.contour)),
        Effect::Stroke(_) | Effect::ColorOverlay { .. } | Effect::GradientOverlay { .. } | Effect::PatternOverlay { .. } => true,
    }
}

/// A `layer.layerStyle.replace` step as the Set of the layer's effects: the loaded Set while its
/// effects, switch and layer are unchanged, else the effects written afresh (a snapshot with the
/// dialog's values on top is written as it plays). Blending Options go in a Set of their own
/// before it ([`blending_set_to`]). Global light, the master switch off and effects the
/// descriptor cannot hold (a custom contour of more than 16 points, once the effects are written
/// afresh) have no place in it.
pub(super) fn effects_set_to(p: &Value) -> Option<Descriptor> {
    let object = p.as_object()?;
    // The dialog's Blending Options go in a Set of their own ([`blending_set_to`]).
    if object.keys().any(|k| !matches!(k.as_str(), "layer" | "effects" | "blendingOptions" | VISIBLE | EFFECTS_SOURCE)) {
        return None;
    }
    // The Set records the switch on; a step that turns it off has no Set the loader plays.
    if !matches!(object.get(VISIBLE), None | Some(Value::Null) | Some(Value::Bool(true))) {
        return None;
    }
    let effects = snapshot_effects(p).or_else(|| built_effects(p))?;
    if !effects.iter().all(writable) {
        return None;
    }
    if let Some(source) = object.get(EFFECTS_SOURCE) {
        let source = Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(source.as_str()?)?).ok()?;
        if let Mapped::Steps(loaded) = effects_set_from(&source)
            && let [(_, q)] = loaded.as_slice()
            && q.get("layer") == p.get("layer")
            && q.get(VISIBLE) == p.get(VISIBLE)
            && snapshot_effects(q).as_ref() == Some(&effects)
        {
            return Some(source);
        }
    }
    if !effects.iter().all(contours_fit) {
        return None;
    }
    let mut fx = photocraft_io::effects_map::effects_descriptor(true, &effects);
    fx.class_id = Id::new("Lefx");
    // A step without the switch keeps the layer's on play; so does its Set without one.
    if object.get(VISIBLE).and_then(Value::as_bool) != Some(true) {
        fx.items.retain(|(k, _)| !k.is("masterFXSwitch"));
    }
    // Two of a kind the descriptor holds only once would lose one.
    if photocraft_io::effects_map::effects_from_descriptor(&fx).1.len() != effects.len() {
        return None;
    }
    let D::Reference(mut layer) = super::descriptors::layer_ref(p)? else { return None };
    let mut r = vec![ReferenceItem::Property { class: class("Prpr"), key: Id::new("Lefx") }];
    r.append(&mut layer);
    Some(desc("null").with("null", D::Reference(r)).with("T   ", D::Descriptor(fx)))
}

/// The Layer Style dialog's Blending Options, which `layer.layerStyle.replace` carries whole, as a
/// Set of the layer that goes before the Set of its effects (#17071): opacity, fill, mode and (on
/// the target layer) the Advanced checkboxes, each as the step carries it. `Some(None)`: the step
/// carries none of them, nothing to write. `None`: a changed value the Set has no key for
/// (channels, knockout, Blend If, the interior and mask options), so the step stays unexported
/// rather than play back without it.
pub(super) fn blending_set_to(p: &Value) -> Option<Option<Descriptor>> {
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
        // The step sets every value it carries, so the ones the Set has a key for are written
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
    Some(Some(desc("null").with("null", layer_ref(p)?).with("T   ", D::Descriptor(t))))
}
