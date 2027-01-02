//! File Info template operations edit packets, not the active document.
use craft_metadata::xmp_templates::{self, TemplateMode, TemplatePacket};
use serde_json::{Value, json};

use super::{EMPTY_PACKET, EngineError, Result, Session, read_file_info, write_file_info};

pub use craft_metadata::xmp_templates::MAX_TEMPLATE_BYTES;

fn error(message: impl Into<String>) -> EngineError {
    EngineError::Other(format!("Metadata template: {}", message.into()))
}

/// Whether File Info's Basic page edits the property with this namespace and local name.
fn editable(uri: &str, local: &str) -> bool {
    matches!(
        (uri, local),
        ("http://purl.org/dc/elements/1.1/", "title" | "creator" | "description" | "subject" | "rights")
            | ("http://ns.adobe.com/photoshop/1.0/", "AuthorsPosition")
            | ("http://ns.adobe.com/xap/1.0/rights/", "Marked" | "WebStatement")
    )
}

fn parse(packet: &str) -> Result<TemplatePacket> {
    TemplatePacket::parse(packet, editable).map_err(|why| error(why.to_string()))
}

/// Validate a complete packet before it can replace document metadata.
pub fn validate_template(packet: &str) -> Result<()> {
    xmp_templates::validate_template(packet, editable).map_err(|why| error(why.to_string()))
}

/// Merge properties by namespace URI and local name; append mode extends the document's lists.
pub fn merge_template(base: &str, template: &str, mode: &str) -> Result<String> {
    let mode = match mode {
        "replaceAll" => TemplateMode::ReplaceAll,
        "replaceMatching" => TemplateMode::ReplaceMatching,
        "append" => TemplateMode::Append,
        _ => return Err(error("unknown import mode")),
    };
    xmp_templates::merge_template(base, template, mode, editable).map_err(|why| error(why.to_string()))
}

fn changed_fields(current: &Value, fields: &Value) -> serde_json::Map<String, Value> {
    current
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, old)| fields.get(key).filter(|value| !super::unchanged_file_info_value(key, value, old)).map(|value| (key.clone(), value.clone())))
        .collect()
}

/// The parsed packet's Basic properties as a packet of their own, on its own subject or the default one.
fn basic_packet(packet: &TemplatePacket, default_subject: bool) -> Result<String> {
    packet.selected_xml(default_subject, editable).map_err(|why| error(why.to_string()))
}

/// The properties of File Info's Basic page, as the canonical prefixes of [`canonical`] name them.
const BASIC_NAMES: [&str; 8] =
    ["dc:title", "dc:creator", "dc:description", "dc:subject", "dc:rights", "photoshop:AuthorsPosition", "xmpRights:Marked", "xmpRights:WebStatement"];

const NAMESPACES: [(&str, &str); 5] = [
    ("rdf", super::RDF_NS),
    ("x", "adobe:ns:meta/"),
    ("dc", "http://purl.org/dc/elements/1.1/"),
    ("photoshop", "http://ns.adobe.com/photoshop/1.0/"),
    ("xmpRights", "http://ns.adobe.com/xap/1.0/rights/"),
];

/// Names by namespace, whatever prefix a packet binds: its Basic properties match [`BASIC_NAMES`].
fn canonical() -> craft_xml::Canonical<'static> {
    craft_xml::Canonical::new(&NAMESPACES)
}

/// The Basic properties of each `rdf:Description` that has any, in packet order, as one packet each.
fn subject_packets(source: &str) -> Vec<String> {
    let names = canonical();
    let Ok(root) = craft_xml::Options::canonical(&names).parse(source.trim_start_matches('\u{feff}').as_bytes()) else { return Vec::new() };
    let rdf = match root.name.as_str() {
        "rdf:RDF" => Some(&root),
        "x:xmpmeta" | "x:xapmeta" => root.child("rdf:RDF"),
        _ => None,
    };
    rdf.into_iter()
        .flat_map(|rdf| rdf.children("rdf:Description"))
        .filter_map(|description| {
            let mut basic = craft_xml::El::new("rdf:Description");
            for (name, value) in description.attrs.iter().filter(|(name, _)| BASIC_NAMES.contains(&name.as_str())) {
                basic.set_attr(name, value);
            }
            for property in description.elements().filter(|property| BASIC_NAMES.contains(&property.name.as_str())) {
                basic.push(property.clone());
            }
            (!basic.attrs.is_empty() || !basic.children.is_empty()).then(|| craft_xml::El::new("rdf:RDF").with_child(basic).to_xml())
        })
        .collect()
}

/// Whether a read File Info field has no value: nothing, or Copyright Status not set.
fn blank(key: &str, value: &Value) -> bool {
    match value {
        Value::String(text) => text.is_empty() || (key == "copyrightStatus" && text == "unknown"),
        Value::Array(list) => list.is_empty(),
        _ => false,
    }
}

/// The fields `selected` read from one subject of `source`, each blank one filled from the first
/// other subject that has it, in packet order. Packets that spread their fields over several
/// subjects (an edit under `rdf:about=""` beside the rest under the file's own subject) show whole.
fn merge_subjects(selected: Value, source: &str) -> Value {
    let mut fields = match selected {
        Value::Object(fields) => fields,
        other => return other,
    };
    if fields.iter().all(|(key, value)| !blank(key, value)) {
        return Value::Object(fields);
    }
    for subject in subject_packets(source) {
        let Value::Object(other) = super::read_basic_fields(Some(&subject)) else { continue };
        for (key, value) in fields.iter_mut() {
            if blank(key, value)
                && let Some(found) = other.get(key).filter(|found| !blank(key, found))
            {
                *value = found.clone();
            }
        }
    }
    Value::Object(fields)
}

/// The byte range of each attribute of the start tag `tag` that is not a namespace declaration,
/// from the white space before its name to its closing quote, with its name.
fn tag_attributes(tag: &str) -> Vec<(&str, std::ops::Range<usize>)> {
    let b = tag.as_bytes();
    let mut at = 1;
    while at < b.len() && !b[at].is_ascii_whitespace() && !matches!(b[at], b'>' | b'/') {
        at += 1;
    }
    let mut found = Vec::new();
    loop {
        let from = at;
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if b.get(at).is_none_or(|c| matches!(c, b'>' | b'/')) {
            break;
        }
        let name_at = at;
        while b.get(at).is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b'=' | b'>')) {
            at += 1;
        }
        let name = &tag[name_at..at];
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if b.get(at) != Some(&b'=') {
            break;
        }
        at += 1;
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let Some(&quote) = b.get(at).filter(|c| matches!(c, b'"' | b'\'')) else { break };
        at += 1;
        let Some(len) = b[at..].iter().position(|&c| c == quote) else { break };
        at += len + 1;
        if name != "xmlns" && !name.starts_with("xmlns:") {
            found.push((name, from..at));
        }
    }
    found
}

/// `source` without the Basic properties `names` ([`BASIC_NAMES`]) of every `rdf:Description`: its
/// property elements and its attributes, for the subjects of the packet's own `rdf:RDF`. A property
/// inside another property stays, a nested `rdf:RDF` in it included.
fn remove_properties(source: &str, names: &[&str]) -> String {
    struct Open {
        name: String,
        start: usize,
        subject: bool,
        cut: bool,
    }
    let skipped = source.len() - source.trim_start_matches('\u{feff}').len();
    let canonical = canonical();
    let mut events = craft_xml::Options::canonical(&canonical).events(&source.as_bytes()[skipped..]);
    let mut open: Vec<Open> = Vec::new();
    let mut cuts: Vec<std::ops::Range<usize>> = Vec::new();
    loop {
        let event = match events.next() {
            Ok(Some(event)) => event,
            Ok(None) => break,
            // A packet that cannot be read through is not edited beyond what the shared editor did.
            Err(_) => return source.to_owned(),
        };
        let span = events.span();
        match event {
            craft_xml::Event::Start { name, attrs } => {
                // Only the packet's own `rdf:RDF` (the root, or the child of its `x:xmpmeta` wrapper) has subjects;
                // one inside a property is opaque content.
                let own_rdf = match open.as_slice() {
                    [rdf] => rdf.name == "rdf:RDF",
                    [wrapper, rdf] => matches!(wrapper.name.as_str(), "x:xmpmeta" | "x:xapmeta") && rdf.name == "rdf:RDF",
                    _ => false,
                };
                let subject = name == "rdf:Description" && own_rdf;
                let cut = open.last().is_some_and(|parent| parent.subject) && names.contains(&name.as_str());
                if subject {
                    let hits: Vec<usize> = attrs.iter().enumerate().filter(|(_, (attr, _))| names.contains(&attr.as_str())).map(|(at, _)| at).collect();
                    if !hits.is_empty() {
                        let start = skipped + span.start;
                        let raw = tag_attributes(&source[start..skipped + span.end]);
                        // Each read attribute is one written one, or the tag is left as it is.
                        if raw.len() == attrs.len() {
                            cuts.extend(hits.into_iter().map(|at| start + raw[at].1.start..start + raw[at].1.end));
                        }
                    }
                }
                open.push(Open { name, start: skipped + span.start, subject, cut });
            }
            craft_xml::Event::End { .. } => {
                if let Some(closed) = open.pop()
                    && closed.cut
                {
                    cuts.push(closed.start..skipped + span.end);
                }
            }
            _ => {}
        }
    }
    cuts.sort_by_key(|cut| std::cmp::Reverse(cut.start));
    let mut out = source.to_owned();
    for cut in cuts {
        out.replace_range(cut, "");
    }
    out
}

/// The Basic properties of `fields` that a write clears: they are taken out of every subject, so
/// that no other subject's value shows in their place.
fn clear_everywhere(source: String, fields: &serde_json::Map<String, Value>) -> String {
    let cleared = |key: &str, value: &Value| match key {
        "copyrightStatus" => !matches!(value.as_str(), Some("copyrighted" | "publicDomain")),
        "copyrightUrl" => value.as_str().is_none_or(str::is_empty),
        _ => super::INFO_FIELDS.iter().find(|(name, _, _)| *name == key).is_some_and(|(_, _, kind)| super::field_values(kind, value).is_empty()),
    };
    let names: Vec<&str> = super::INFO_FIELDS
        .iter()
        .chain([("copyrightStatus", "xmpRights:Marked", ""), ("copyrightUrl", "xmpRights:WebStatement", "")].iter())
        .filter(|(key, _, _)| fields.get(*key).is_some_and(|value| cleared(key, value)))
        .map(|(_, name, _)| *name)
        .collect();
    if names.is_empty() { source } else { remove_properties(&source, &names) }
}

/// The fields File Info shows for `source`: those of its selected subject, and for each one that
/// leaves blank, the value of another subject.
pub(super) fn basic_fields(source: &str) -> Result<Value> {
    let selected = super::read_basic_fields(Some(&basic_packet(&parse(source)?, false)?));
    Ok(merge_subjects(selected, source))
}

/// Apply Basic edits only to the packet's own editable properties. The legacy text
/// writer sees a Basic-only packet, so it cannot remove same-spelled opaque descendants.
pub(super) fn write_basic(source: Option<&str>, fields: &Value) -> Result<String> {
    let packet = parse(source.unwrap_or(EMPTY_PACKET))?;
    let basic = basic_packet(&packet, true)?;
    // The values File Info shows, so a field that sits under another subject and was not edited stays there.
    let mut current = super::read_basic_fields(Some(&basic));
    if let Some(source) = source {
        current = merge_subjects(current, source);
    }
    let fields = changed_fields(&current, fields);
    let written = write_file_info(Some(&basic), &Value::Object(fields.clone()));
    let replaced = packet.replace_selected(&written, editable).map_err(|why| error(why.to_string()))?;
    Ok(clear_everywhere(replaced, &fields))
}

/// Ordinary edits retain the original packet's lexical envelope and all untouched properties.
/// Unsupported imported packets keep the pre-template writer's policy; a supported write error
/// is propagated instead of falling back after a partial attempt.
pub(super) fn write_existing(source: Option<&str>, fields: &Value) -> Result<String> {
    let Some(source) = source else { return Ok(write_file_info(None, fields)) };
    let Ok(basic) = parse(source).and_then(|packet| basic_packet(&packet, false)) else {
        return Ok(write_file_info(Some(source), fields));
    };
    let current = merge_subjects(super::read_basic_fields(Some(&basic)), source);
    let changed = changed_fields(&current, fields);
    if changed.is_empty() {
        return Ok(source.to_owned());
    }
    // A self-closing RDF root has no insertion site; retain the existing replacement policy.
    if super::rdf_end_scan(source).is_none() {
        return Ok(write_file_info(Some(source), fields));
    }
    let keys: Vec<_> = super::INFO_FIELDS
        .into_iter()
        .chain([("copyrightStatus", "xmpRights:Marked", ""), ("copyrightUrl", "xmpRights:WebStatement", "")])
        .filter(|(key, _, _)| changed.contains_key(*key))
        .filter_map(|(_, name, _)| {
            let (prefix, local) = name.split_once(':')?;
            let uri = match prefix {
                "dc" => "http://purl.org/dc/elements/1.1/",
                "photoshop" => "http://ns.adobe.com/photoshop/1.0/",
                "xmpRights" => "http://ns.adobe.com/xap/1.0/rights/",
                _ => return None,
            };
            Some((uri, local))
        })
        .collect();
    let replacement = write_file_info(None, &Value::Object(changed.clone()));
    let edited = xmp_templates::edit_in_place(source, &keys, &replacement, editable).map_err(|why| error(why.to_string()))?;
    Ok(clear_everywhere(edited, &changed))
}

fn text<'a>(value: &'a Value, key: &str) -> Result<Option<&'a str>> {
    value.get(key).map(|v| v.as_str().ok_or_else(|| error(format!("{key} must be text")))).transpose()
}

/// `base` (a blank or missing one is an empty packet) as a template packet with the Basic `fields` written to it.
fn draft_packet(base: Option<&str>, fields: &Value) -> Result<String> {
    let base = base
        .filter(|base| !base.trim().is_empty())
        .map(|base| merge_template(base, base, "replaceAll"))
        .transpose()
        .map_err(|why| error(format!("cannot use the existing metadata as a template ({why})")))?;
    let packet = write_basic(base.as_deref(), fields)?;
    validate_template(&packet)?;
    Ok(packet)
}

fn current_packet(session: &Session, operation: &Value) -> Result<String> {
    let document = &session.active().ok_or(EngineError::NoDocument)?.doc;
    let base = text(operation, "base")?.or(document.metadata.xmp.as_deref());
    let fields = operation.get("fields").cloned().unwrap_or_else(|| json!({}));
    if !fields.is_object() {
        return Err(error("fields must be an object"));
    }
    draft_packet(base, &fields)
}

/// The metadata `xmp` becomes when the template packets of `imports` (a list of `{packet, mode}`) are
/// merged into it one after the other, or `None` for an empty list. A step that records the imports
/// instead of their result keeps the properties of the document it is played on.
pub(super) fn import_all(xmp: Option<&str>, imports: &Value) -> Result<Option<String>> {
    let list = imports.as_array().ok_or_else(|| error("imports must be a list"))?;
    let mut merged: Option<String> = None;
    for import in list {
        let template = text(import, "packet")?.ok_or_else(|| error("an import needs a packet"))?;
        let mode = text(import, "mode")?.unwrap_or("replaceAll");
        let base = if mode == "replaceAll" { String::new() } else { draft_packet(merged.as_deref().or(xmp), &json!({}))? };
        merged = Some(merge_template(&base, template, mode)?);
    }
    Ok(merged)
}

pub(super) fn operation(session: &Session, operation: &Value) -> Result<Value> {
    match text(operation, "action")?.ok_or_else(|| error("an action is required"))? {
        "export" => {
            let packet = current_packet(session, operation)?;
            if let Some(path) = text(operation, "path")? {
                super::super::write_file(path, packet.as_bytes())?;
            }
            Ok(json!({"packet":packet}))
        }
        "apply" => {
            let template = if let Some(packet) = text(operation, "packet")? {
                packet.to_owned()
            } else {
                let path = text(operation, "path")?.ok_or_else(|| error("a packet or path is required"))?;
                let bytes = super::super::read_file_limited(path, MAX_TEMPLATE_BYTES as u64).map_err(|why| error(why.to_string()))?;
                String::from_utf8(bytes).map_err(|_| error("the XMP file is not UTF-8"))?
            };
            let mode = text(operation, "mode")?.unwrap_or("replaceAll");
            let base = if mode == "replaceAll" { String::new() } else { current_packet(session, operation)? };
            let packet = merge_template(&base, &template, mode)?;
            let mut reply = json!({"fields":read_file_info(Some(&packet)),"packet":packet});
            // The read-only pages of the merged metadata, with the document's own EXIF.
            let exif = session.active().ok_or(EngineError::NoDocument)?.doc.metadata.exif.as_deref().map(Vec::as_slice);
            if let Value::Object(reply) = &mut reply {
                super::insert_read_only_pages(reply, exif, Some(&packet));
            }
            Ok(reply)
        }
        "list" => list(text(operation, "folder")?.ok_or_else(|| error("a folder is required"))?),
        _ => Err(error("unknown action")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn list(folder: &str) -> Result<Value> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(json!({"templates":[]})),
        Err(why) => return Err(error(why.to_string())),
    };
    let mut files = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= 8192 {
            return Err(error("the templates folder has too many entries"));
        }
        let entry = entry.map_err(|why| error(why.to_string()))?;
        let path = entry.path();
        // A template linked into the folder counts through its target; a link with no target, or to
        // something that is not a file, is not a template.
        if !std::fs::metadata(&path).is_ok_and(|target| target.is_file()) {
            continue;
        }
        if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xmp")) {
            continue;
        }
        let (Some(path_text), Some(name)) = (path.to_str(), path.file_stem().and_then(|name| name.to_str())) else { continue };
        files.push(json!({"name":name,"path":path_text}));
    }
    files.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"templates":files}))
}

#[cfg(target_arch = "wasm32")]
fn list(_: &str) -> Result<Value> {
    Err(error("template folders are unavailable in the browser"))
}
