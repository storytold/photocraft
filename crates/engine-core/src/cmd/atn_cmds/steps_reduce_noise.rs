//! Reduce Noise (`denoise`, #31790). The filter can apply only the composite settings.
use super::descriptors::{PCT, desc, long, pct};
use super::fields::{Mapped, step};
use super::tables::channel_ref;
use super::{D, Descriptor, Id, Map, ReferenceItem, Value, json};

pub(super) const COMMAND: &str = "filter.noise.reduceNoise";

/// One spelling of an identifier. The file format keeps a four-character code and a string ID of
/// the same bytes apart, so a spelling matches only its own kind.
#[derive(Clone, Copy)]
enum K {
    /// A four-character code, such as `ClNs`.
    Code(&'static [u8; 4]),
    /// A string ID, such as `colorNoise` or `blue`.
    Name(&'static str),
}

impl K {
    fn matches(self, id: &Id) -> bool {
        match (self, id) {
            (K::Code(code), Id::Code(found)) => code == found,
            (K::Name(name), Id::Str(found)) => name.as_bytes() == found.as_slice(),
            _ => false,
        }
    }
}

/// Match either spelling of a setting once. Unknown or repeated keys must survive as a kept step.
fn fields<'a, const N: usize>(d: &'a Descriptor, keys: [&[K]; N]) -> Option<[Option<&'a D>; N]> {
    let mut values = [None; N];
    for (key, value) in &d.items {
        let slot = keys.iter().position(|names| names.iter().any(|name| name.matches(key)))?;
        if values[slot].replace(value).is_some() {
            return None;
        }
    }
    Some(values)
}

fn channel(value: &D) -> Option<usize> {
    let D::Reference(items) = value else { return None };
    let [ReferenceItem::Enumerated { class, type_id, value }] = items.as_slice() else { return None };
    let kind = [K::Code(b"Chnl"), K::Name("channel")];
    if !kind.iter().any(|k| k.matches(&class.class_id)) || !kind.iter().any(|k| k.matches(type_id)) {
        return None;
    }
    let names = [
        [K::Code(b"Cmps"), K::Name("composite")],
        [K::Code(b"Rd  "), K::Name("red")],
        [K::Code(b"Grn "), K::Name("grain")],
        [K::Code(b"Bl  "), K::Name("blue")],
    ];
    names.iter().position(|spellings| spellings.iter().any(|k| k.matches(value)))
}

fn composite(entries: &[D]) -> Option<(i32, i32)> {
    let mut seen = [false; 4];
    let mut settings = (6, 60);
    for entry in entries {
        let D::Descriptor(d) = entry else { return None };
        if !K::Name("channelDenoiseParams").matches(&d.class_id) {
            return None;
        }
        let [source, amount, edge] =
            fields(d, [&[K::Code(b"Chnl"), K::Name("channel")], &[K::Code(b"Amnt"), K::Name("amount")], &[K::Code(b"EdgF"), K::Name("edgeFidelity")]])?;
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
    let [channels, color, sharpen, jpeg, preset] = fields(
        d,
        [
            &[K::Name("channelDenoise")],
            &[K::Code(b"ClNs"), K::Name("colorNoise")],
            &[K::Code(b"Shrp"), K::Name("sharpen")],
            &[K::Name("removeJPEGArtifact")],
            &[K::Name("preset")],
        ],
    )?;
    // The preset has no effect and is not written back, so only a well-formed name may be dropped.
    match preset {
        None => {}
        Some(D::Text(name)) if String::from_utf16(&name.0).is_ok() => {}
        Some(_) => return None,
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
    let keys = ["strength", "preserveDetails", "reduceColorNoise", "sharpenDetails", "removeJpegArtifact"];
    // A recording made without parameters is JSON null: the filter then runs on its defaults.
    let empty = Map::new();
    let object = match p {
        Value::Null => &empty,
        Value::Object(object) => object,
        _ => return None,
    };
    // The descriptor has no field for a target, so an explicit one (even `pixels`, which ignores a
    // selected mask or channel that the omitted target follows) cannot be written back.
    if object.keys().any(|k| !keys.contains(&k.as_str())) {
        return None;
    }
    let number = |key: &str, default, max| match object.get(key) {
        None => Some(default),
        Some(v) => v.as_f64().filter(|n| (0.0..=max).contains(n)),
    };
    let strength = number("strength", 6.0, 10.0)?;
    let details = number("preserveDetails", 60.0, 100.0)?;
    if strength.fract() != 0.0 || details.fract() != 0.0 {
        return None;
    }
    let jpeg = match object.get("removeJpegArtifact") {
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
