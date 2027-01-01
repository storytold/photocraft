//! Make Work Path from the current selection (#29312).
use super::descriptors::{PX, class, class_ref, code, desc, get_ref, jnum, jstr, px};
use super::fields::{Mapped, step};
use super::{AtnEvent, AtnItem, D, Descriptor, ReferenceItem, Value, json};

pub(super) const COMMAND: &str = "select.toWorkPath";
const SOURCE: &str = "_atnSelectionPathDescriptor";
/// The event and panel name bytes an imported step was stored with, when they are not the
/// canonical Make ones (`Mk  `, "Make").
const EVENT: &str = "_atnSelectionPathEvent";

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

/// Remember an imported step's event and panel name bytes when they differ from the ones the
/// exporter writes for Make (the string event `make`, a localised panel name).
pub(super) fn remember_item(item: &AtnItem, steps: &mut [(String, Value)]) {
    let [(id, Value::Object(p))] = steps else { return };
    if id != COMMAND || (item.event == AtnEvent::Code(*b"Mk  ") && item.dictionary == b"Make") {
        return;
    }
    let kind = match item.event {
        AtnEvent::Code(_) => "code",
        AtnEvent::Name(_) => "name",
    };
    let dictionary = photocraft_paint::tile::b64_encode(&item.dictionary);
    p.insert(EVENT.into(), json!({"event": item.event.id(), "eventKind": kind, "dictionary": dictionary}));
}

/// The remembered event and panel name bytes, if they are present and still name the Make event.
fn recorded_event(p: &Value) -> Option<(AtnEvent, Vec<u8>)> {
    let r = p.get(EVENT)?;
    if r.as_object()?.len() != 3 {
        return None;
    }
    let event = jstr(r, "event")?;
    let event = match jstr(r, "eventKind")? {
        "code" => AtnEvent::Code(event.as_bytes().try_into().ok()?),
        "name" => AtnEvent::name(event),
        _ => return None,
    };
    if !super::events::event_for(&event).is_some_and(|e| e.name == "make") {
        return None;
    }
    let dictionary = photocraft_paint::tile::b64_decode(jstr(r, "dictionary")?)?;
    Some((event, dictionary))
}

/// The event and panel name a step exports with, when it keeps the ones it was imported with.
pub(super) fn exported_event(id: &str, p: &Value) -> Option<(AtnEvent, Vec<u8>)> {
    if id == COMMAND { recorded_event(p) } else { None }
}

/// A step whose parameters this mapping cannot express stays a PhotoCraft library event, as it
/// did before the mapping, unless it carries imported metadata that is no longer valid.
pub(super) fn refused_stays_native(id: &str, p: &Value) -> bool {
    id == COMMAND && p.get(SOURCE).is_none() && p.get(EVENT).is_none()
}

/// The tolerance a step records: absent or `null` is the default, a number must survive the
/// conversion to a double exactly. `None` means the value cannot be expressed.
fn tolerance_of(p: &Value) -> Option<Option<f64>> {
    let number = match p.get("tolerance") {
        None | Some(Value::Null) => return Some(None),
        Some(Value::Number(n)) => n,
        Some(_) => return None,
    };
    let f = number.as_f64().filter(|f| f.is_finite())?;
    let exact = match (number.as_i64(), number.as_u64()) {
        (Some(i), _) => f as i128 == i128::from(i),
        (None, Some(u)) => f as i128 == i128::from(u),
        (None, None) => true,
    };
    exact.then_some(Some(f))
}

pub(super) fn to(p: &Value) -> Option<Descriptor> {
    if p.as_object()?.keys().any(|key| key != SOURCE && key != EVENT && key != "tolerance") {
        return None;
    }
    if p.get(EVENT).is_some() {
        recorded_event(p)?;
    }
    let tolerance = tolerance_of(p)?;
    if p.get(SOURCE).is_some() {
        let source = Descriptor::from_bytes(&photocraft_paint::tile::b64_decode(jstr(p, SOURCE)?)?).ok()?;
        if jnum(&read(&source)?, "tolerance") == tolerance {
            return Some(source);
        }
    }
    Some(descriptor(tolerance))
}
