//! Photoshop's channel and colour steps (#10609): Split Channels, Merge Spot Channel, Trap and
//! Match Color, with the keys Photoshop records.

use super::descriptors::{PCT, PX, boolean, color_desc, desc, enm, get_obj, num, pct, px, target_ref, text, trimmed};
use super::events::pixel_target;
use super::fields::{Mapped, step};
use super::steps_make::strict_name;
use super::{D, Descriptor, Map, ReferenceItem, UnicodeString, Value, json};
use std::ops::RangeInclusive;

/// Whether every key of `d` is one of `keys` (codes compare without their space padding).
fn only_keys(d: &Descriptor, keys: &[&str]) -> bool {
    d.items.iter().all(|(k, _)| keys.contains(&trimmed(k).as_str()))
}

/// The step's `key` read by `read` (its space padding ignored, as `only_keys` admits it),
/// `default` when the step leaves it out, `None` when it holds a value `read` can't take: that
/// is still the step's setting, so the step is kept rather than played with the default. A key
/// recorded more than once is `None` too: the step saves one value, so it would drop the other.
fn setting<T>(d: &Descriptor, key: &str, read: impl Fn(&D) -> Option<T>, default: T) -> Option<T> {
    let mut found = d.items.iter().filter(|(k, _)| trimmed(k) == key.trim_end());
    match (found.next(), found.next()) {
        (Some((_, v)), None) => read(v),
        (None, _) => Some(default),
        (Some(_), Some(_)) => None,
    }
}

/// Whether `p` sets nothing but `allowed` (a `null` counts as unset).
fn sets_only(p: &Value, allowed: &[&str]) -> bool {
    p.as_object().is_none_or(|m| m.iter().all(|(k, v)| v.is_null() || allowed.contains(&k.as_str())))
}

/// Split Channels (`splitChannels`). Its `documentIDs` are the documents the split made when it
/// was recorded, so they mean nothing on replay: the step splits the active document and closes
/// it, as Photoshop's does.
pub(super) fn split_from(d: &Descriptor) -> Mapped {
    if only_keys(d, &["documentIDs"]) { step("channel.split", json!({})) } else { Mapped::Unsupported { harmless: false } }
}

/// Written without `documentIDs`, which only a run of the split can know. Keeping the original
/// open has no Photoshop counterpart.
pub(super) fn split_to(_: &str, p: &Value) -> Option<Descriptor> {
    let closes = p.get("closeOriginal").is_none_or(|v| v.is_null() || *v == Value::Bool(true));
    (sets_only(p, &["closeOriginal"]) && closes).then(|| desc("null"))
}

/// Merge Spot Channel (`mergeSpotChannel`): an empty step merges the targeted spot channel.
pub(super) fn merge_spot_from(d: &Descriptor) -> Mapped {
    if d.items.is_empty() { step("channel.mergeSpot", json!({})) } else { Mapped::Unsupported { harmless: false } }
}

/// A step naming its channel cannot be written: the event has no key for it.
pub(super) fn merge_spot_to(_: &str, p: &Value) -> Option<Descriptor> {
    sets_only(p, &[]).then(|| desc("null"))
}

/// Trap's widest width: Photoshop clamps larger ones to it.
const MAX_TRAP: f64 = 32767.0;

/// Trap's narrowest width, the command's `width:px>=1`. Photoshop's own minimum wasn't
/// measured, so a narrower recorded width isn't clamped up to it.
const MIN_TRAP: f64 = 1.0;

/// A width in `#Pxl`, the unit Trap saves: a width in another unit (points, millimetres) or
/// without one would load as that many pixels and save back as pixels.
fn pixels(v: &D) -> Option<f64> {
    match v {
        D::UnitFloat { unit, value } if *unit == PX && value.is_finite() => Some(*value),
        _ => None,
    }
}

/// Trap (`Trap`): `Wdth` in pixels. A step without `Wdth` plays the command's 1 px, written
/// out so it saves back as the width it plays. A width that isn't a number of pixels, or is
/// below `MIN_TRAP`, keeps the Photoshop step.
pub(super) fn trap_from(d: &Descriptor) -> Mapped {
    if !only_keys(d, &["Wdth"]) {
        return Mapped::Unsupported { harmless: false };
    }
    match setting(d, "Wdth", |v| pixels(v).map(Some), None) {
        Some(Some(w)) if w >= MIN_TRAP => step("image.trap", json!({"width": w.min(MAX_TRAP)})),
        Some(None) => step("image.trap", json!({"width": MIN_TRAP})),
        _ => Mapped::Unsupported { harmless: false },
    }
}

/// `Wdth` is always written: the command traps 1 px when the step leaves the width out. A
/// width outside `MIN_TRAP..=MAX_TRAP` refuses the step rather than being clamped to another
/// value. The event has no key for `flatten` (the answer to "Flatten layers?"): the step is
/// written without it. A loaded step cancels if the layers need consent to flatten.
pub(super) fn trap_to(_: &str, p: &Value) -> Option<Descriptor> {
    if !sets_only(p, &["width", "flatten"]) {
        return None;
    }
    let width = match p.get("width") {
        None | Some(Value::Null) => 1.0,
        Some(v) => v.as_f64().filter(|n| (MIN_TRAP..=MAX_TRAP).contains(n))?,
    };
    Some(desc("null").with("Wdth", px(width)))
}

/// Match Color's integer keys in recorded order: (key, param, default, the command's range).
const MATCH_COLOR: &[(&str, &str, i32, RangeInclusive<i32>)] =
    &[("Lght", "luminance", 100, 1..=200), ("ClrR", "intensity", 100, 1..=200), ("Fade", "fade", 0, 0..=100)];

/// Match Color (`matchColor`) without a source, as Photoshop records it (`noReference`). A
/// step that matches another image (`noReference` false, or not a Boolean) names no source
/// here, so it keeps the Photoshop step, as does a setting that isn't an integer: the step
/// saves its settings as integers, so it couldn't write a fraction, a large integer or a unit
/// back as recorded. A setting outside the command's range keeps the step too: the command
/// would clamp it, and Photoshop's handling of it wasn't measured.
pub(super) fn match_color_from(d: &Descriptor) -> Mapped {
    match match_color_params(d) {
        Some(p) => step("image.adjustments.matchColor", Value::Object(p)),
        None => Mapped::Unsupported { harmless: false },
    }
}

fn match_color_params(d: &Descriptor) -> Option<serde_json::Map<String, Value>> {
    if !only_keys(d, &["Lght", "ClrR", "Fade", "noReference", "selection"]) || !setting(d, "noReference", boolean, true)? {
        return None;
    }
    let mut p = serde_json::Map::new();
    // `selection` true is Ignore Selection when Applying Adjustment unchecked (the command's
    // default); a step without it had the box checked (#25767). Another value keeps the step.
    if !setting(d, "selection", |v| matches!(v, D::Boolean(true)).then_some(true), false)? {
        p.insert("ignoreSelection".into(), Value::Bool(true));
    }
    for (key, param, default, range) in MATCH_COLOR {
        let integer = |v: &D| match v {
            D::Integer(n) if range.contains(n) => Some(Value::from(*n)),
            _ => None,
        };
        p.insert((*param).into(), setting(d, key, integer, Value::from(*default))?);
    }
    Some(p)
}

/// Every key in recorded order. A source document or layer, Neutralize or a Use Selection option
/// has no key in the event, so such a step is refused; Ignore Selection when Applying Adjustment
/// is written as `selection` true when it is off and as no key when it is on. The integers refuse
/// a fraction or a value outside the command's range, which it plays clamped. A negative `source` is the
/// dialog's Source "None", which the command plays without a source, so it is written as one
/// (as is a `sourceLayer` with it, which the command then ignores).
pub(super) fn match_color_to(_: &str, p: &Value) -> Option<Descriptor> {
    let off = |k: &str| p.get(k).is_none_or(|v| v.is_null() || *v == Value::Bool(false));
    let no_source = p.get("source").is_none_or(|v| v.is_null() || v.as_i64().is_some_and(|i| i < 0));
    if !no_source
        || !pixel_target(p)
        || !sets_only(
            p,
            &[
                "target",
                "source",
                "sourceLayer",
                "luminance",
                "intensity",
                "fade",
                "neutralize",
                "useSelectionInSource",
                "useSelectionInTarget",
                "ignoreSelection",
            ],
        )
        || !["neutralize", "useSelectionInSource", "useSelectionInTarget"].iter().all(|k| off(k))
    {
        return None;
    }
    let mut d = desc("null");
    for (key, param, default, range) in MATCH_COLOR {
        let n = match p.get(*param) {
            None | Some(Value::Null) => f64::from(*default),
            Some(v) => v.as_f64()?,
        };
        if n.fract() != 0.0 || !(f64::from(*range.start())..=f64::from(*range.end())).contains(&n) {
            return None;
        }
        d = d.with(key, D::Integer(n as i32));
    }
    let d = d.with("noReference", D::Boolean(true));
    // Ignore Selection when Applying Adjustment: written as no `selection` key when on (#25767).
    match p.get("ignoreSelection") {
        Some(Value::Bool(true)) => Some(d),
        None | Some(Value::Null | Value::Bool(false)) => Some(d.with("selection", D::Boolean(true))),
        Some(_) => None,
    }
}

/// Spot channel steps whose parameters the standard ATN form has no key for (`fromSelection: false`,
/// a channel named by index or name, `indicates`, `opacity`, etc.) stay PhotoCraft's own event,
/// as before these events were mapped, rather than refusing export (#32131).
pub(super) fn refused_stays_native(id: &str) -> bool {
    matches!(id, "channel.newSpot" | "channel.options")
}

fn is_spot_class(c: &Descriptor) -> bool {
    matches!(trimmed(&c.class_id).as_str(), "SCch" | "spotColorChannel")
}

/// An RGB colour object (`RGBC` with `Rd  `, `Grn `, `Bl  ` in 0..=255) as `#rrggbb` for whole
/// values, or `[r, g, b]` in `0..=1` when any component is fractional so saving preserves it.
/// Library/book colours (`BkCl` with `book`, `bookID`, `bookKey`) and any other colour class or
/// unknown key return `None` so the step stays kept and reported rather than playing a wrong ink.
fn rgb_color_value(v: &D) -> Option<Value> {
    let (D::Descriptor(c) | D::GlobalObject(c)) = v else { return None };
    if !matches!(trimmed(&c.class_id).as_str(), "RGBC" | "RGBColor") || !only_keys(c, &["Rd", "Grn", "Bl"]) {
        return None;
    }
    let channel = |key: &str| {
        setting(
            c,
            key,
            |v| match v {
                D::Double(n) if n.is_finite() && (0.0..=255.0).contains(n) => Some(Some(*n)),
                D::Integer(n) if (0..=255).contains(n) => Some(Some(f64::from(*n))),
                _ => None,
            },
            None,
        )?
    };
    let (r, g, b) = (channel("Rd")?, channel("Grn")?, channel("Bl")?);
    if r.fract() == 0.0 && g.fract() == 0.0 && b.fract() == 0.0 {
        Some(Value::String(format!("#{:02x}{:02x}{:02x}", r as u8, g as u8, b as u8)))
    } else {
        Some(json!([r / 255.0, g / 255.0, b / 255.0]))
    }
}

fn spot_color_desc(v: &Value) -> Option<Descriptor> {
    match v {
        Value::String(s) => color_desc(s),
        Value::Array(a) if a.len() == 3 => {
            let ch = |i: usize| a.get(i)?.as_f64().filter(|n| n.is_finite() && (0.0..=1.0).contains(n)).map(|n| n * 255.0);
            Some(desc("RGBC").with("Rd  ", D::Double(ch(0)?)).with("Grn ", D::Double(ch(1)?)).with("Bl  ", D::Double(ch(2)?)))
        }
        _ => None,
    }
}

fn spot_opacity(v: &D) -> Option<Value> {
    match v {
        D::Integer(n) if (0..=100).contains(n) => Some(Value::from(*n)),
        D::UnitFloat { unit, value } if *unit == PCT && value.is_finite() && (0.0..=100.0).contains(value) => {
            Some(if value.fract() == 0.0 { Value::from(*value as i64) } else { Value::from(*value) })
        }
        _ => None,
    }
}

fn spot_solidity_value(v: &Value) -> Option<D> {
    let n = v.as_f64()?;
    if !n.is_finite() || !(0.0..=100.0).contains(&n) {
        return None;
    }
    Some(if n.fract() == 0.0 { D::Integer(n as i32) } else { pct(n) })
}

/// New Spot Channel (`make` with `Nw  ` = `spotColorChannel` / `SCch`). Returns `None` when the
/// `make` step is not for a spot channel so `make_from` can try other shapes.
pub(super) fn spot_make_from(d: &Descriptor) -> Option<Mapped> {
    let is_spot = d.items.iter().any(|(k, v)| trimmed(k) == "Nw" && matches!(v, D::Descriptor(o) | D::GlobalObject(o) if is_spot_class(o)));
    if !is_spot {
        return None;
    }
    Some(match spot_make_params(d) {
        Some(p) => step("channel.newSpot", Value::Object(p)),
        None => Mapped::Unsupported { harmless: false },
    })
}

fn single_item<'a>(d: &'a Descriptor, key: &str) -> Option<&'a D> {
    let mut found = d.items.iter().filter(|(k, _)| trimmed(k) == key.trim_end());
    match (found.next(), found.next()) {
        (Some((_, v)), None) => Some(v),
        _ => None,
    }
}

fn spot_object<'a>(d: &'a Descriptor, key: &str) -> Option<&'a Descriptor> {
    match single_item(d, key)? {
        D::Descriptor(o) | D::GlobalObject(o) if is_spot_class(o) => Some(o),
        _ => None,
    }
}

fn spot_make_params(d: &Descriptor) -> Option<Map<String, Value>> {
    if !only_keys(d, &["Nw"]) {
        return None;
    }
    let obj = spot_object(d, "Nw")?;
    if !only_keys(obj, &["Nm", "Clr", "Opct"]) {
        return None;
    }
    let name = setting(
        obj,
        "Nm",
        |v| match v {
            D::Text(t) => strict_name(t).filter(|s| !s.is_empty()).map(Some),
            _ => None,
        },
        None,
    )??;
    let color = setting(obj, "Clr", |v| rgb_color_value(v).map(Some), None)??;
    let solidity = setting(obj, "Opct", |v| spot_opacity(v).map(Some), None)?;
    let mut p = Map::new();
    p.insert("name".into(), Value::String(name));
    p.insert("color".into(), color);
    if let Some(s) = solidity {
        p.insert("solidity".into(), s);
    }
    Some(p)
}

/// Export `channel.newSpot` as `make` with `Nw  ` = `SCch`. Steps without a name or with
/// parameters the standard form has no key for (such as `fromSelection: false`) return `None` so
/// they stay PhotoCraft's own event without losing them.
pub(super) fn spot_make_to(p: &Value) -> Option<Descriptor> {
    if !sets_only(p, &["name", "color", "solidity", "fromSelection"]) || p.get("fromSelection").is_some_and(|v| !v.is_null() && *v != Value::Bool(true)) {
        return None;
    }
    let name = p.get("name").and_then(Value::as_str).filter(|n| !n.is_empty() && !n.contains('\0'))?;
    let color = match p.get("color") {
        None | Some(Value::Null) => color_desc("#ff0000")?,
        Some(v) => spot_color_desc(v)?,
    };
    let solidity = match p.get("solidity") {
        None | Some(Value::Null) => D::Integer(0),
        Some(v) => spot_solidity_value(v)?,
    };
    let spot = desc("SCch").with("Nm  ", text(name)).with("Clr ", D::Descriptor(color)).with("Opct", solidity);
    Some(desc("null").with("Nw  ", D::Descriptor(spot)))
}

/// Spot Channel Options (`set` on the current channel `Chnl` ordinal `Trgt`, with `T   ` = `SCch`
/// holding only the changed keys).
pub(super) fn spot_set_from(d: &Descriptor, r: &[ReferenceItem]) -> Mapped {
    match spot_set_params(d, r) {
        Some(p) => step("channel.options", Value::Object(p)),
        None => Mapped::Unsupported { harmless: false },
    }
}

fn spot_set_params(d: &Descriptor, r: &[ReferenceItem]) -> Option<Map<String, Value>> {
    let [ReferenceItem::Enumerated { class, type_id, value }] = r else { return None };
    if trimmed(&class.class_id) != "Chnl" || trimmed(type_id) != "Ordn" || trimmed(value) != "Trgt" {
        return None;
    }
    if !only_keys(d, &["null", "T"]) {
        return None;
    }
    if !matches!(single_item(d, "null"), Some(D::Reference(_))) {
        return None;
    }
    let to = spot_object(d, "T")?;
    if to.items.is_empty() || !only_keys(to, &["Nm", "Clr", "Opct"]) {
        return None;
    }
    let mut p = Map::new();
    if let Some(name) = setting(
        to,
        "Nm",
        |v| match v {
            D::Text(t) => strict_name(t).filter(|s| !s.is_empty() && s.trim() == s).map(Some),
            _ => None,
        },
        None,
    )? {
        p.insert("name".into(), Value::String(name));
    }
    if let Some(color) = setting(to, "Clr", |v| rgb_color_value(v).map(Some), None)? {
        p.insert("color".into(), color);
    }
    if let Some(solidity) = setting(to, "Opct", |v| spot_opacity(v).map(Some), None)? {
        p.insert("solidity".into(), solidity);
    }
    if p.is_empty() {
        return None;
    }
    p.insert("spotOnly".into(), Value::Bool(true));
    Some(p)
}

/// Export `channel.options` on the current spot channel as `set` (`Chnl` `Ordn.Trgt`, `T   ` =
/// `SCch` with only the keys present). Only steps with `spotOnly: true` export as `SCch`;
/// unrestricted `channel.options` steps (which can also edit a plain alpha channel), steps naming
/// a channel by index/name, carrying `indicates` or `opacity`, or carrying an explicit
/// `color: null` (which resets color to default red at playback) return `None` so they stay
/// PhotoCraft's own event.
pub(super) fn spot_set_to(p: &Value) -> Option<Descriptor> {
    if !sets_only(p, &["channel", "name", "color", "solidity", "spotOnly"])
        || p.get("channel").is_some_and(|v| !v.is_null())
        || p.get("spotOnly") != Some(&Value::Bool(true))
    {
        return None;
    }
    let mut to = desc("SCch");
    if let Some(v) = p.get("name").filter(|v| !v.is_null()) {
        let name = v.as_str().filter(|n| !n.is_empty() && n.trim() == *n && !n.contains('\0'))?;
        to = to.with("Nm  ", text(name));
    }
    if let Some(v) = p.get("color") {
        let color = spot_color_desc(v)?;
        to = to.with("Clr ", D::Descriptor(color));
    }
    if let Some(v) = p.get("solidity").filter(|v| !v.is_null()) {
        to = to.with("Opct", spot_solidity_value(v)?);
    }
    (!to.items.is_empty()).then(|| desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(to)))
}

/// A `Nm  ` text that saves back unchanged and isn't empty.
fn exact_channel_name(v: &D) -> Option<String> {
    let D::Text(original) = v else { return None };
    let name = original.to_string_lossy();
    (!name.is_empty() && (*original == UnicodeString::new_nul(&name) || *original == UnicodeString::new(&name))).then_some(name)
}

fn channel_indicates_from(v: &D) -> Option<&'static str> {
    match v {
        D::Enumerated { type_id, value } if type_id.is("MskI") => match trimmed(value).as_str() {
            "MskA" => Some("masked"),
            "SlcA" => Some("selected"),
            _ => None,
        },
        _ => None,
    }
}

fn channel_indicates_to(v: &Value) -> Option<&'static str> {
    match v.as_str()? {
        "masked" | "maskedAreas" => Some("MskA"),
        "selected" | "selectedAreas" => Some("SlcA"),
        _ => None,
    }
}

/// An `RGBC` colour holding exactly one whole 0..255 value per component: the form the step saves
/// back unchanged. Other colour classes, repeated or extra keys and out-of-range values stay kept steps.
fn channel_color_from(v: &D) -> Option<String> {
    let (D::Descriptor(c) | D::GlobalObject(c)) = v else { return None };
    if !c.class_id.is("RGBC") || !only_keys(c, &["Rd", "Grn", "Bl"]) {
        return None;
    }
    let component = |key: &str| setting(c, key, |v| num(v).filter(|n| n.fract() == 0.0 && (0.0..=255.0).contains(n)).map(Some), None)?;
    Some(format!("#{:02x}{:02x}{:02x}", component("Rd")? as u8, component("Grn")? as u8, component("Bl")? as u8))
}

fn channel_opacity_from(v: &D) -> Option<Value> {
    match v {
        D::Integer(n) if (0..=100).contains(n) => Some(Value::from(*n)),
        D::UnitFloat { unit, value } if *unit == PCT && value.is_finite() && (0.0..=100.0).contains(value) => Some(Value::from(*value)),
        _ => None,
    }
}

fn channel_opacity_to(v: &Value) -> Option<i32> {
    let n = v.as_f64()?;
    (n.is_finite() && n.fract() == 0.0 && (0.0..=100.0).contains(&n)).then_some(n as i32)
}

fn channel_attrs_from(ch: &Descriptor) -> Option<Map<String, Value>> {
    if !ch.class_id.is("Chnl") || !only_keys(ch, &["Nm", "ClrI", "Clr", "Opct"]) {
        return None;
    }
    let mut p = Map::new();
    if let Some(name) = setting(ch, "Nm", |v| exact_channel_name(v).map(Some), None)? {
        p.insert("name".into(), Value::String(name));
    }
    if let Some(indicates) = setting(ch, "ClrI", |v| channel_indicates_from(v).map(Some), None)? {
        p.insert("indicates".into(), Value::String(indicates.into()));
    }
    if let Some(color) = setting(ch, "Clr", |v| channel_color_from(v).map(Some), None)? {
        p.insert("color".into(), Value::String(color));
    }
    if let Some(opacity) = setting(ch, "Opct", |v| channel_opacity_from(v).map(Some), None)? {
        p.insert("opacity".into(), opacity);
    }
    Some(p)
}

fn is_target_channel_ref(v: &D) -> Option<()> {
    let D::Reference(r) = v else { return None };
    match r.as_slice() {
        [ReferenceItem::Enumerated { class, type_id, value }] if class.class_id.is("Chnl") && type_id.is("Ordn") && value.is("Trgt") => Some(()),
        _ => None,
    }
}

/// New Channel (`Mk  ` with `Nw  ` = a `Chnl` object, #31193). Returns `None` when `Nw  ` is not a
/// `Chnl` object so other Make shapes (layer mask, Calculations, New Document) stay untouched.
pub(super) fn channel_new_from(d: &Descriptor) -> Option<Mapped> {
    let nw = get_obj(d, "Nw  ")?;
    if !nw.class_id.is("Chnl") {
        return None;
    }
    let params = (only_keys(d, &["Nw"]) && setting(d, "Nw", |v| matches!(v, D::Descriptor(_) | D::GlobalObject(_)).then_some(()), ()).is_some())
        .then(|| channel_attrs_from(nw))
        .flatten();
    Some(match params {
        Some(p) => step("channel.new", Value::Object(p)),
        None => Mapped::Unsupported { harmless: false },
    })
}

/// New Channel as `Mk  ` with `Nw  ` = a `Chnl` object (#31193). Steps with parameters the standard
/// form has no key for (such as `fill`) return `None` so they stay native library events.
pub(super) fn channel_new_to(p: &Value) -> Option<Descriptor> {
    if !(p.is_object() || p.is_null()) || !sets_only(p, &["name", "indicates", "color", "opacity"]) {
        return None;
    }
    let mut ch = desc("Chnl");
    if let Some(v) = p.get("name").filter(|v| !v.is_null()) {
        // A trailing NUL would be stripped on import, so keep such names in native form.
        let name = v.as_str().filter(|s| !s.is_empty() && !s.ends_with('\0'))?;
        ch = ch.with("Nm  ", text(name));
    }
    let indicates = match p.get("indicates").filter(|v| !v.is_null()) {
        Some(v) => channel_indicates_to(v)?,
        None => "MskA",
    };
    ch = ch.with("ClrI", enm("MskI", indicates));
    let color = match p.get("color").filter(|v| !v.is_null()) {
        Some(v) => color_desc(v.as_str()?)?,
        None => color_desc("#ff0000")?,
    };
    ch = ch.with("Clr ", D::Descriptor(color));
    let opacity = match p.get("opacity").filter(|v| !v.is_null()) {
        Some(v) => channel_opacity_to(v)?,
        None => 50,
    };
    ch = ch.with("Opct", D::Integer(opacity));
    Some(desc("null").with("Nw  ", D::Descriptor(ch)))
}

/// Channel Options (`setd` on the current channel with `T   ` = a `Chnl` object, #31193).
pub(super) fn channel_options_from(d: &Descriptor) -> Mapped {
    let params = (|| {
        if !only_keys(d, &["null", "T"]) {
            return None;
        }
        setting(d, "null", |v| is_target_channel_ref(v).map(Some), None)??;
        let p = setting(
            d,
            "T",
            |v| match v {
                // `channel.options` trims a name (and drops one left empty), so only a name that is
                // its own trim plays as the name the step records.
                D::Descriptor(o) | D::GlobalObject(o) => {
                    channel_attrs_from(o).filter(|p| p.get("name").and_then(Value::as_str).is_none_or(|n| n == n.trim())).map(Some)
                }
                _ => None,
            },
            None,
        )??;
        (!p.is_empty()).then_some(p)
    })();
    match params {
        Some(p) => step("channel.options", Value::Object(p)),
        None => Mapped::Unsupported { harmless: false },
    }
}

/// Channel Options as `setd` on the current channel with `T   ` = a `Chnl` object holding only the
/// changed keys (#31193). Steps that name a specific channel (by index, name, `"quickMask"`,
/// `"mask"`), convert to a spot channel, or set parameters the standard form has no key for return
/// `None` so they stay native library events.
pub(super) fn channel_options_to(p: &Value) -> Option<Descriptor> {
    // A null `color` plays as red (`channel.options` resets it), which no absent key can record.
    if !p.is_object() || !sets_only(p, &["name", "indicates", "color", "opacity"]) || p.get("color").is_some_and(Value::is_null) {
        return None;
    }
    let mut ch = desc("Chnl");
    if let Some(v) = p.get("name").filter(|v| !v.is_null()) {
        // The command trims the name, and a trailing NUL would be stripped on import.
        let name = v.as_str().filter(|s| !s.is_empty() && *s == s.trim() && !s.ends_with('\0'))?;
        ch = ch.with("Nm  ", text(name));
    }
    if let Some(v) = p.get("indicates").filter(|v| !v.is_null()) {
        ch = ch.with("ClrI", enm("MskI", channel_indicates_to(v)?));
    }
    if let Some(v) = p.get("color").filter(|v| !v.is_null()) {
        ch = ch.with("Clr ", D::Descriptor(color_desc(v.as_str()?)?));
    }
    if let Some(v) = p.get("opacity").filter(|v| !v.is_null()) {
        ch = ch.with("Opct", D::Integer(channel_opacity_to(v)?));
    }
    if ch.items.is_empty() {
        return None;
    }
    Some(desc("null").with("null", target_ref("Chnl")).with("T   ", D::Descriptor(ch)))
}

/// Channel Options on the current channel: a spot channel (`T   ` = `SCch`, #32131) or an alpha
/// channel (`T   ` = `Chnl`, #31193).
pub(super) fn options_from(d: &Descriptor, r: &[ReferenceItem]) -> Mapped {
    if spot_object(d, "T").is_some() { spot_set_from(d, r) } else { channel_options_from(d) }
}

/// Channel Options to `setd`: the spot form for `spotOnly` steps, else the alpha channel form.
pub(super) fn options_to(p: &Value) -> Option<Descriptor> {
    spot_set_to(p).or_else(|| channel_options_to(p))
}
