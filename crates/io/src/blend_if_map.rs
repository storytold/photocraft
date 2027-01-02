//! Blend If descriptors shared by Photoshop actions and style libraries.

use craft_psd::descriptor::{Class, Descriptor, Id, ReferenceItem, UnicodeString, Value as D};
use serde_json::{Value, json};

/// `Chnl` enumeration ↔ the per-channel keys of the adjustment commands.
pub const CHANNELS: &[(&str, &str)] = &[
    ("Rd", "red"),
    ("Grn", "green"),
    ("Bl", "blue"),
    ("Gry", "gray"),
    ("Cyn", "cyan"),
    ("Mgnt", "magenta"),
    ("Yllw", "yellow"),
    ("Blck", "black"),
    // Lab Lightness: Photoshop rejects `Lmnc` ("luminance") on a Lab document (#9384).
    ("Lght", "lightness"),
    ("A", "a"),
    ("B", "b"),
];

/// The channel key of a `Chnl` enumeration. `Lmnc` is what PhotoCraft wrote for Lightness before
/// #9384; reading it keeps those actions loading.
pub fn channel_of(code: &str) -> Option<&'static str> {
    CHANNELS.iter().find(|(id, _)| *id == code.trim_end()).map(|(_, name)| *name).or_else(|| (code.trim_end() == "Lmnc").then_some("lightness"))
}

/// The slider keys of one `Blnd` entry: This Layer, then Underlying Layer, each black low and
/// high, white low and high.
const BLEND_IF_KEYS: [[&str; 4]; 2] = [["SrcB", "Srcl", "SrcW", "Srcm"], ["DstB", "Dstl", "DstW", "Dstt"]];

/// A `Blnd` list as `layer.layerStyle.blendingOptions`' `blendIf`. Each entry's sliders are
/// whole levels 0..255 (also in a 16-bit document); Underlying Layer may be missing. None for
/// anything else, so the step stays a kept Photoshop step.
pub fn blend_if_from(list: &[D]) -> Option<Value> {
    decode(list, false)
}

/// Styles may specify only the underlying range. Actions require the source range.
pub(crate) fn decode(list: &[D], style: bool) -> Option<Value> {
    let mut out = Vec::with_capacity(list.len());
    for e in list {
        let D::Descriptor(e) = e else { return None };
        if e.items.iter().any(|(k, _)| !k.is("Chnl") && !BLEND_IF_KEYS.iter().flatten().any(|b| k.is(b))) {
            return None;
        }
        let D::Reference(r) = e.get("Chnl")? else { return None };
        let ReferenceItem::Enumerated { value, .. } = r.first()? else { return None };
        let id = std::str::from_utf8(value.as_bytes()).ok()?.trim_end();
        let channel = match id {
            "Cmps" if style => json!(0),
            "Cmps" => json!("gray"),
            _ => json!(channel_of(id)?),
        };
        let range = |keys: &[&str; 4]| -> Option<Option<Value>> {
            let v: Vec<Option<i32>> = keys
                .iter()
                .map(|k| match e.get(k) {
                    Some(D::Integer(i)) if (0..=255).contains(i) => Some(*i),
                    _ => None,
                })
                .collect();
            match v.iter().flatten().count() {
                0 if keys.iter().all(|k| e.get(k).is_none()) => Some(None),
                // Each pair ordered on its own, as the command takes them; an inverted pair stays a
                // Photoshop step.
                4 => {
                    let q: Vec<i32> = v.into_iter().flatten().collect();
                    (q[0] <= q[1] && q[2] <= q[3]).then(|| Some(json!(q)))
                }
                _ => None,
            }
        };
        let source = range(&BLEND_IF_KEYS[0])?;
        let dest = range(&BLEND_IF_KEYS[1])?;
        if source.is_none() && (!style || dest.is_none()) {
            return None;
        }
        let mut m = json!({"channel": channel});
        if let Some(s) = source {
            m["thisLayer"] = s;
        }
        if let Some(u) = dest {
            m["underlying"] = u;
        }
        out.push(m);
    }
    (!out.is_empty()).then_some(Value::Array(out))
}

/// `blendIf` back as a `Blnd` list: named channels and whole levels only (an index or `null`
/// reset has no Photoshop form).
pub fn blend_if_to(v: &Value) -> Option<D> {
    encode(v, false)
}

/// Preserve omitted sliders and distinguish a style's composite slot from named Gray.
pub(crate) fn encode(v: &Value, style: bool) -> Option<D> {
    let entries = match v {
        Value::Array(a) => a.iter().collect::<Vec<_>>(),
        Value::Object(_) => vec![v],
        _ => return None,
    };
    let mut list = Vec::with_capacity(entries.len());
    for e in entries {
        let o = e.as_object()?;
        if o.keys().any(|k| !matches!(k.as_str(), "channel" | "thisLayer" | "underlying")) {
            return None;
        }
        let id = match e.get("channel") {
            None | Some(Value::Null) => "Gry",
            Some(Value::String(c)) if c == "grey" => "Gry",
            Some(Value::String(c)) => CHANNELS.iter().find(|(_, name)| *name == c)?.0,
            Some(c) if style && c.as_u64() == Some(0) => "Cmps",
            _ => return None,
        };
        let reference = ReferenceItem::Enumerated {
            class: Class { name: UnicodeString::new_nul(""), class_id: Id::new("Chnl") },
            type_id: Id::new("Chnl"),
            value: Id::new(&format!("{id:<4}")),
        };
        let mut d = Descriptor::new("Blnd").with("Chnl", D::Reference(vec![reference]));
        for (param, keys) in [("thisLayer", &BLEND_IF_KEYS[0]), ("underlying", &BLEND_IF_KEYS[1])] {
            let Some(r) = e.get(param) else {
                if param == "thisLayer" && (!style || !o.contains_key("underlying")) {
                    return None;
                }
                continue;
            };
            let r: Vec<f64> = r.as_array()?.iter().map(Value::as_f64).collect::<Option<_>>()?;
            let q = match r.as_slice() {
                [b, w] => [*b, *b, *w, *w],
                [a, b, c, w] => [*a, *b, *c, *w],
                _ => return None,
            };
            if !q.iter().all(|x| (0.0..=255.0).contains(x) && x.fract() == 0.0) || q[0] > q[1] || q[2] > q[3] {
                return None;
            }
            for (k, x) in keys.iter().zip(q) {
                d = d.with(k, D::Integer(x as i32));
            }
        }
        list.push(D::Descriptor(d));
    }
    Some(D::List(list))
}
