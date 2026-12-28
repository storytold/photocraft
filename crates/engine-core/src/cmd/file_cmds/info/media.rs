//! Namespace and source ranges for Dynamic Media XMP come from the XML reader.
//! Only an explicitly edited property is replaced. Structural fields are read
//! through their own RDF resource, so a nested property's name never shadows a
//! document property.
//! Mapping: [XMP Dynamic Media namespace and data types](https://developer.adobe.com/xmp/docs/xmp-namespaces/xmp-dm/).

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Map, Value, json};
use std::ops::Range;

use super::{EngineError, RDF_NS as RDF, Result, valid_xml_text, xml_escape};

const DM: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const DIM: &str = "http://ns.adobe.com/xap/1.0/sType/Dimensions#";
const MAX_FIELD_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Date,
    Real,
    Key,
    Timecode,
}

const EDITABLE: &[(&str, &str, Kind)] = &[
    ("artist", "artist", Kind::Text),
    ("album", "album", Kind::Text),
    ("genre", "genre", Kind::Text),
    ("composer", "composer", Kind::Text),
    ("engineer", "engineer", Kind::Text),
    ("releaseDate", "releaseDate", Kind::Date),
    ("comments", "comment", Kind::Text),
    ("numberOfBeats", "numberOfBeats", Kind::Real),
    ("tempo", "tempo", Kind::Real),
    ("rootNote", "key", Kind::Key),
    ("instrument", "instrument", Kind::Text),
    ("tapeName", "tapeName", Kind::Text),
    ("scene", "scene", Kind::Text),
    ("shotTake", "shotName", Kind::Text),
    ("shotDate", "shotDate", Kind::Date),
    ("logComment", "logComment", Kind::Text),
    ("alternateTapeName", "altTapeName", Kind::Text),
    ("alternateTimecode", "altTimecode", Kind::Timecode),
];

const READ_ONLY: &[(&str, &str, &str)] = &[
    ("trackNumber", DM, "trackNumber"),
    ("creationDate", XMP, "CreateDate"),
    ("creatorTool", XMP, "CreatorTool"),
    ("sampleRate", DM, "audioSampleRate"),
    ("sampleType", DM, "audioSampleType"),
    ("channels", DM, "audioChannelType"),
    ("audioFormat", DM, "audioCompressor"),
    ("stretchMode", DM, "stretchMode"),
    ("frameRate", DM, "videoFrameRate"),
    ("compressor", DM, "videoCompressor"),
    ("fieldOrder", DM, "videoFieldOrder"),
    ("alphaMode", DM, "videoAlphaMode"),
    ("pixelAspectRatio", DM, "videoPixelAspectRatio"),
];

const STRUCTURED: &[(&str, &str, &str, &str)] = &[
    ("durationValue", "duration", DM, "value"),
    ("durationScale", "duration", DM, "scale"),
    ("frameWidth", "videoFrameSize", DIM, "w"),
    ("frameHeight", "videoFrameSize", DIM, "h"),
    ("startTimecode", "startTimecode", DM, "timeValue"),
];

/// Accept XMP's date precision levels and the date separators entered in File Info.
pub fn normalize_media_date(raw: &str) -> Option<String> {
    let input = raw.trim();
    if input.is_empty() {
        return Some(String::new());
    }
    if input.len() > 40 {
        return None;
    }
    let normalized = input.replace('/', "-").replace(' ', "T");
    let bytes = normalized.as_bytes();
    for precision in [4, 7, 10] {
        if bytes.len() == precision {
            let date = match precision {
                4 => format!("{normalized}-01-01"),
                7 => format!("{normalized}-01"),
                _ => normalized.clone(),
            };
            if date.as_bytes().get(..4)?.iter().all(u8::is_ascii_digit) && NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_ok() {
                return Some(normalized);
            }
            return None;
        }
    }
    let exact = bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && bytes.get(10) == Some(&b'T')
        && bytes.get(13) == Some(&b':')
        && [5..7, 8..10, 11..13, 14..16].into_iter().all(|range| bytes.get(range).is_some_and(|part| part.iter().all(u8::is_ascii_digit)));
    if !exact || !bytes.get(..4)?.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let with_seconds = match bytes.get(16) {
        None | Some(b'Z' | b'+' | b'-') => format!("{}:00{}", normalized.get(..16)?, normalized.get(16..)?),
        Some(b':') if bytes.get(17..19).is_some_and(|seconds| seconds.iter().all(u8::is_ascii_digit)) => normalized.clone(),
        _ => return None,
    };
    (NaiveDateTime::parse_from_str(&with_seconds, "%Y-%m-%dT%H:%M:%S%.f").is_ok() || DateTime::parse_from_rfc3339(&with_seconds).is_ok()).then_some(normalized)
}

fn bad(key: &str, reason: &str) -> EngineError {
    EngineError::BadParams { cmd: "file.fileInfo".into(), msg: format!("{key}: {reason}") }
}

pub(super) struct Edit {
    property: &'static str,
    kind: Kind,
    value: String,
}

fn checked_text<'a>(key: &str, value: &'a Value) -> Result<&'a str> {
    let text = value.as_str().ok_or_else(|| bad(key, "expected a string"))?;
    if text.len() > MAX_FIELD_BYTES || !valid_xml_text(text) {
        return Err(bad(key, "text exceeds the field limit or contains invalid XML characters"));
    }
    Ok(text)
}

/// The edits `params` asks for. A key whose value equals the one `current` (from [`read`]) shows is
/// not an edit and is not validated: a `file.fileInfo` result sent back unchanged stays valid
/// whatever the packet stores. Title and copyright are Basic fields and are checked by the caller.
pub(super) fn edits(params: &Value, current: &Map<String, Value>) -> Result<Vec<Edit>> {
    EDITABLE
        .iter()
        .filter_map(|&(key, property, kind)| params.get(key).map(|value| (key, property, kind, value)))
        .filter(|&(key, _, _, value)| current.get(key) != Some(value))
        .map(|(key, property, kind, value)| {
            let text = checked_text(key, value)?;
            let value = match kind {
                Kind::Date => normalize_media_date(text).ok_or_else(|| bad(key, "expected a valid full or partial date"))?,
                Kind::Real if !text.is_empty() && !text.parse::<f64>().is_ok_and(f64::is_finite) => return Err(bad(key, "expected a finite number")),
                Kind::Key if !text.is_empty() && !["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"].contains(&text) => {
                    return Err(bad(key, "expected a musical note from C through B"));
                }
                _ => text.to_owned(),
            };
            Ok(Edit { property, kind, value })
        })
        .collect()
}

fn parse(source: &str) -> Option<Document<'_>> {
    Document::parse_with_options(source, ParsingOptions { nodes_limit: 250_000, ..ParsingOptions::default() }).ok()
}

fn is_name(node: Node<'_, '_>, ns: &str, name: &str) -> bool {
    node.has_tag_name((ns, name))
}

fn rdf<'a, 'input>(document: &'a Document<'input>) -> Option<Node<'a, 'input>> {
    let root = document.root_element();
    if is_name(root, RDF, "RDF") {
        return Some(root);
    }
    if ["xmpmeta", "xapmeta"].iter().any(|name| is_name(root, "adobe:ns:meta/", name)) {
        return root.children().find(|&child| is_name(child, RDF, "RDF"));
    }
    None
}

fn descriptions<'a, 'input: 'a>(root: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    root.children().filter(|&node| is_name(node, RDF, "Description"))
}

enum Property<'a, 'input> {
    Attr(roxmltree::Attribute<'a, 'input>),
    Element(Node<'a, 'input>),
}

impl Property<'_, '_> {
    fn value(&self) -> String {
        match self {
            Self::Attr(attr) => attr.value().to_owned(),
            Self::Element(node) => node.children().filter(Node::is_text).filter_map(|text| text.text()).collect(),
        }
    }

    fn range(&self) -> Range<usize> {
        match self {
            Self::Attr(attr) => attr.range(),
            Self::Element(node) => node.range(),
        }
    }
}

fn properties<'a, 'input: 'a>(resource: Node<'a, 'input>, ns: &'a str, name: &'a str) -> impl Iterator<Item = Property<'a, 'input>> {
    resource
        .attributes()
        .filter(move |attr| attr.namespace() == Some(ns) && attr.name() == name)
        .map(Property::Attr)
        .chain(resource.children().filter(move |&node| is_name(node, ns, name)).map(Property::Element))
}

fn resource<'a, 'input>(node: Node<'a, 'input>) -> Node<'a, 'input> {
    node.children().find(|&child| is_name(child, RDF, "Description")).unwrap_or(node)
}

fn property_value(root: Node<'_, '_>, ns: &str, name: &str) -> String {
    descriptions(root).find_map(|desc| properties(desc, ns, name).next()).map_or_else(String::new, |prop| prop.value())
}

fn struct_value(root: Node<'_, '_>, property: &str, ns: &str, name: &str) -> String {
    descriptions(root)
        .flat_map(|desc| properties(desc, DM, property))
        .find_map(|prop| match prop {
            Property::Element(node) => properties(resource(node), ns, name).next(),
            Property::Attr(_) => None,
        })
        .map_or_else(String::new, |prop| prop.value())
}

pub(super) fn read(packet: &str) -> Map<String, Value> {
    let parsed = parse(packet);
    let root = parsed.as_ref().and_then(rdf);
    let value = |ns, name| root.map_or_else(String::new, |root| property_value(root, ns, name));
    let structured = |property, ns, field| root.map_or_else(String::new, |root| struct_value(root, property, ns, field));
    let mut result = Map::new();
    for &(key, property, kind) in EDITABLE {
        let mut text = match kind {
            Kind::Timecode => structured(property, DM, "timeValue"),
            _ => value(DM, property),
        };
        if key == "shotTake" && text.is_empty() {
            text = value(DM, "takeNumber");
        }
        result.insert(key.into(), json!(text));
    }
    for &(key, ns, name) in READ_ONLY {
        result.insert(key.into(), json!(value(ns, name)));
    }
    for &(key, property, ns, field) in STRUCTURED {
        result.insert(key.into(), json!(structured(property, ns, field)));
    }
    result.insert(
        "loop".into(),
        match value(DM, "loop").as_str() {
            "True" | "true" | "1" => json!(true),
            "False" | "false" | "0" => json!(false),
            _ => Value::Null,
        },
    );
    result
}

fn element(name: &str, value: &str) -> String {
    format!("<xmpDM:{name} xmlns:xmpDM=\"{DM}\">{}</xmpDM:{name}>", xml_escape(value).replace('\r', "&#13;"))
}

/// Insert into the actual element, including the RDF shorthand for empty resources.
fn insert_child(packet: &str, node: Node<'_, '_>, child: String) -> Option<(Range<usize>, String)> {
    let span = node.range();
    let xml = packet.get(span.clone())?;
    if xml.ends_with("/>") {
        let name = xml.get(1..)?.split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>')).next()?;
        return Some((span.end - 2..span.end, format!(">{child}</{name}>")));
    }
    let end = span.start + xml.rfind("</")?;
    Some((end..end, child))
}

fn escape_attribute(value: &str) -> String {
    xml_escape(value).replace('\r', "&#13;").replace('\n', "&#10;").replace('\t', "&#9;")
}

fn insert_timecode_value(packet: &str, node: Node<'_, '_>, container: Node<'_, '_>, value: &str) -> Result<(Range<usize>, String)> {
    if container != node || node.attribute((RDF, "parseType")) == Some("Resource") {
        return insert_child(packet, container, element("timeValue", value)).ok_or_else(|| bad("alternateTimecode", "invalid timecode resource"));
    }
    let format = node
        .attributes()
        .find(|attr| attr.namespace() == Some(DM) && attr.name() == "timeFormat")
        .ok_or_else(|| bad("alternateTimecode", "the existing timecode is not a supported XMP structure"))?;
    // An abbreviated RDF resource keeps its fields as attributes on this property.
    let range = format.range();
    let (prefix, _) = packet[range.clone()].split_once(':').ok_or_else(|| bad("alternateTimecode", "invalid time format attribute"))?;
    let value = escape_attribute(value);
    Ok((range.start..range.start, format!("{prefix}:timeValue=\"{value}\" ")))
}

/// Whether a timecode property holds nothing but its `timeValue` (as attributes or child elements,
/// apart from whitespace), so that it has no time format or foreign data to keep.
fn only_time_value(node: Node<'_, '_>, container: Node<'_, '_>) -> bool {
    container == node
        && node.attributes().all(|attr| attr.namespace() == Some(DM) && attr.name() == "timeValue")
        && node.children().all(|child| if child.is_text() { child.text().is_none_or(|text| text.trim().is_empty()) } else { is_name(child, DM, "timeValue") })
}

fn place_timecode(packet: &str, desc: Node<'_, '_>, edit: &Edit, found: &mut bool, replacements: &mut Vec<(Range<usize>, String)>) -> Result<()> {
    for property in properties(desc, DM, edit.property) {
        let Property::Element(node) = property else {
            replacements.push((property.range(), String::new()));
            continue;
        };
        let container = resource(node);
        if edit.value.is_empty() && only_time_value(node, container) {
            // Clearing the only content would leave an empty element that cannot take a value again.
            replacements.push((node.range(), String::new()));
            continue;
        }
        for field in properties(container, DM, "timeValue") {
            let span = field.range();
            let replacement = if *found || edit.value.is_empty() {
                String::new()
            } else {
                *found = true;
                match field {
                    Property::Element(_) => element("timeValue", &edit.value),
                    Property::Attr(_) => {
                        let (name, _) = packet[span.clone()].split_once('=').ok_or_else(|| bad("alternateTimecode", "invalid timecode attribute"))?;
                        format!("{name}=\"{}\"", escape_attribute(&edit.value))
                    }
                }
            };
            replacements.push((span, replacement));
        }
        if !*found && !edit.value.is_empty() {
            replacements.push(insert_timecode_value(packet, node, container, &edit.value)?);
            *found = true;
        }
    }
    Ok(())
}

pub(super) fn rewrite(packet: &str, edits: &[Edit]) -> Result<Option<String>> {
    if edits.is_empty() {
        return Ok(None);
    }
    let packet = if packet.trim().is_empty() { super::EMPTY_PACKET } else { packet };
    let document = parse(packet).ok_or_else(|| bad("media", "the existing XMP packet cannot be edited safely"))?;
    let root = rdf(&document).ok_or_else(|| bad("media", "the existing XMP packet has no RDF metadata"))?;
    let mut replacements = Vec::new();
    let mut appended = String::new();
    for edit in edits {
        match edit.kind {
            Kind::Timecode => {
                if struct_value(root, edit.property, DM, "timeValue") == edit.value {
                    continue;
                }
                let mut found = false;
                for desc in descriptions(root) {
                    place_timecode(packet, desc, edit, &mut found, &mut replacements)?;
                }
                if !found && !edit.value.is_empty() {
                    let field = element("timeValue", &edit.value);
                    appended.push_str(&format!("<xmpDM:altTimecode xmlns:xmpDM=\"{DM}\" rdf:parseType=\"Resource\">{field}</xmpDM:altTimecode>"));
                }
            }
            _ => {
                let current = property_value(root, DM, edit.property);
                let fallback = if edit.property == "shotName" && current.is_empty() { property_value(root, DM, "takeNumber") } else { String::new() };
                let displayed = if fallback.is_empty() { &current } else { &fallback };
                if displayed == &edit.value {
                    continue;
                }
                // A take number alone comes from the read-only fallback. Remove it
                // only when explicitly clearing that fallback via the combined row.
                let clear_take = !fallback.is_empty() && edit.value.is_empty();
                for desc in descriptions(root) {
                    replacements.extend(properties(desc, DM, edit.property).map(|prop| (prop.range(), String::new())));
                    if clear_take {
                        replacements.extend(properties(desc, DM, "takeNumber").map(|prop| (prop.range(), String::new())));
                    }
                }
                if !edit.value.is_empty() {
                    appended.push_str(&element(edit.property, &edit.value));
                }
            }
        }
    }
    if !appended.is_empty() {
        let about = descriptions(root).find_map(|desc| desc.attribute((RDF, "about"))).unwrap_or_default();
        let about = xml_escape(about);
        let description = format!("<rdf:Description xmlns:rdf=\"{RDF}\" rdf:about=\"{about}\">{appended}</rdf:Description>");
        let replacement = insert_child(packet, root, description).ok_or_else(|| bad("media", "the RDF element cannot accept new properties"))?;
        replacements.push(replacement);
    }
    if replacements.is_empty() {
        return Ok(None);
    }
    let mut changed = packet.to_owned();
    replacements.sort_unstable_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, bytes) in replacements {
        changed.replace_range(range, &bytes);
    }
    Ok(Some(changed))
}
