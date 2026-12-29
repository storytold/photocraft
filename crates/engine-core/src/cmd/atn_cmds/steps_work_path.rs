//! Make Work Path from the current selection (#29312).
use super::descriptors::{PX, class, class_ref, code, desc, get_ref, jnum, jstr, px};
use super::fields::{Mapped, step};
use super::{D, Descriptor, ReferenceItem, Value, json};

pub(super) const COMMAND: &str = "select.toWorkPath";
const SOURCE: &str = "_atnSelectionPathDescriptor";

fn descriptor(tolerance: Option<f64>) -> Descriptor {
    let source = ReferenceItem::Property { class: class("Chnl"), key: code("fsel") };
    let d = desc("null").with("null", class_ref("Path")).with("From", D::Reference(vec![source]));
    match tolerance {
        Some(t) => d.with("Tlrn", px(t)),
        None => d,
    }
}

/// Both required keys and the optional tolerance must account for the entire descriptor.
/// Keep the recorded number here. The command applies its own limits at playback.
fn read(d: &Descriptor) -> Option<Value> {
    let tolerance = d.get("Tlrn");
    if d.items.len() != 2 + usize::from(tolerance.is_some())
        || !matches!(get_ref(d, "null"), Some([ReferenceItem::Class(c)]) if c.class_id.is("Path"))
        || !matches!(get_ref(d, "From"), Some([ReferenceItem::Property { class, key }]) if class.class_id.is("Chnl") && key.is("fsel"))
    {
        return None;
    }
    match tolerance {
        None => Some(json!({})),
        Some(D::UnitFloat { unit: PX, value }) if value.is_finite() => Some(json!({"tolerance": value})),
        _ => None,
    }
}

pub(super) fn from(d: &Descriptor) -> Option<Mapped> {
    let mut params = read(d)?;
    let tolerance = jnum(&params, "tolerance");
    // The importer normalises whole numbers, including negative zero.
    if *d != descriptor(tolerance) || tolerance.is_some_and(|t| t.to_bits() == (-0.0_f64).to_bits()) {
        params[SOURCE] = photocraft_paint::tile::b64_encode(&d.to_bytes()).into();
    }
    Some(step(COMMAND, params))
}

pub(super) fn to(p: &Value) -> Option<Descriptor> {
    if p.as_object()?.keys().any(|key| key != SOURCE && key != "tolerance") {
        return None;
    }
    let tolerance = match p.get("tolerance") {
        Some(_) => Some(jnum(p, "tolerance")?),
        None => None,
    };
    if p.get(SOURCE).is_some() {
        let source = Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(jstr(p, SOURCE)?)?).ok()?;
        if jnum(&read(&source)?, "tolerance") == tolerance {
            return Some(source);
        }
    }
    Some(descriptor(tolerance))
}
