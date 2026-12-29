//! Reduce Noise (`denoise`, #31790). The filter can apply only the composite settings.
use super::descriptors::{PCT, desc, long, pct};
use super::events::pixel_target;
use super::fields::{Mapped, step};
use super::tables::channel_ref;
use super::{D, Descriptor, ReferenceItem, Value, json};

pub(super) const COMMAND: &str = "filter.noise.reduceNoise";

/// Match either spelling of a setting once. Unknown or repeated keys must survive as a kept step.
fn fields<'a, const N: usize>(d: &'a Descriptor, keys: [&[&str]; N]) -> Option<[Option<&'a D>; N]> {
    let mut values = [None; N];
    for (key, value) in &d.items {
        let slot = keys.iter().position(|names| names.iter().any(|name| key.is(name)))?;
        if values[slot].replace(value).is_some() {
            return None;
        }
    }
    Some(values)
}

fn channel(value: &D) -> Option<usize> {
    let D::Reference(items) = value else { return None };
    let [ReferenceItem::Enumerated { class, type_id, value }] = items.as_slice() else { return None };
    if !(class.class_id.is("Chnl") || class.class_id.is("channel")) || !(type_id.is("Chnl") || type_id.is("channel")) {
        return None;
    }
    match value.as_bytes() {
        b"Cmps" | b"composite" => Some(0),
        b"Rd  " | b"red" => Some(1),
        b"Grn " | b"grain" => Some(2),
        b"Bl  " | b"blue" => Some(3),
        _ => None,
    }
}

fn composite(entries: &[D]) -> Option<(i32, i32)> {
    let mut seen = [false; 4];
    let mut settings = (6, 60);
    for entry in entries {
        let D::Descriptor(d) = entry else { return None };
        if !d.class_id.is("channelDenoiseParams") {
            return None;
        }
        let [source, amount, edge] = fields(d, [&["Chnl", "channel"], &["Amnt", "amount"], &["EdgF", "edgeFidelity"]])?;
        let index = channel(source?)?;
        let D::Integer(amount) = *amount? else { return None };
        let details = match edge {
            None => 60,
            Some(D::Integer(n)) if *n >= 0 => (*n).min(100),
            _ => return None,
        };
        if seen[index] || (index != 0 && amount > 0) {
            return None;
        }
        seen[index] = true;
        if index == 0 {
            settings = (amount.clamp(0, 10), details);
        }
    }
    Some(settings)
}

fn percent(value: &D) -> Option<f64> {
    match value {
        D::UnitFloat { unit: PCT, value } if value.is_finite() && *value <= 100.0 => Some(*value),
        _ => None,
    }
}

fn params(d: &Descriptor) -> Option<Value> {
    let [channels, color, sharpen, jpeg, preset] =
        fields(d, [&["channelDenoise"], &["ClNs", "colorNoise"], &["Shrp", "sharpen"], &["removeJPEGArtifact"], &["preset"]])?;
    if !matches!(preset, None | Some(D::Text(_))) {
        return None;
    }
    let (strength, details) = match channels {
        None => composite(&[])?,
        Some(D::List(entries)) => composite(entries)?,
        _ => return None,
    };
    let sharpen = match sharpen {
        None => 25.0,
        Some(v) => percent(v).filter(|n| *n >= 0.0)?,
    };
    let jpeg = match jpeg {
        None => false,
        Some(D::Boolean(b)) => *b,
        _ => return None,
    };
    let color = percent(color?)?.max(0.0);
    Some(json!({"strength": strength, "preserveDetails": details, "reduceColorNoise": color, "sharpenDetails": sharpen, "removeJpegArtifact": jpeg}))
}

pub(super) fn from(d: &Descriptor) -> Mapped {
    match params(d) {
        Some(p) => step(COMMAND, p),
        None => Mapped::Unsupported { harmless: false },
    }
}

pub(super) fn to(_: &str, p: &Value) -> Option<Descriptor> {
    let keys = ["target", "strength", "preserveDetails", "reduceColorNoise", "sharpenDetails", "removeJpegArtifact"];
    if !pixel_target(p) || p.as_object()?.keys().any(|k| !keys.contains(&k.as_str())) {
        return None;
    }
    let number = |key: &str, default, max| match p.get(key) {
        None => Some(default),
        Some(v) => v.as_f64().filter(|n| (0.0..=max).contains(n)),
    };
    let strength = number("strength", 6.0, 10.0)?;
    let details = number("preserveDetails", 60.0, 100.0)?;
    if strength.fract() != 0.0 || details.fract() != 0.0 {
        return None;
    }
    let jpeg = match p.get("removeJpegArtifact") {
        None => false,
        Some(v) => v.as_bool()?,
    };
    let entry = desc("channelDenoiseParams").with("Chnl", channel_ref(None)).with("Amnt", long(strength)).with("EdgF", long(details));
    Some(
        desc("null")
            .with("channelDenoise", D::List(vec![D::Descriptor(entry)]))
            .with("ClNs", pct(number("reduceColorNoise", 45.0, 100.0)?))
            .with("Shrp", pct(number("sharpenDetails", 25.0, 100.0)?))
            .with("removeJPEGArtifact", D::Boolean(jpeg)),
    )
}
