//! File Info template operations edit packets, not the active document.
use std::collections::BTreeMap;

use craft_metadata::xmp_templates::{self, TemplateMode, TemplatePacket};
use craft_xml::El;
use serde_json::{Value, json};

use super::{EMPTY_PACKET, EngineError, Result, Session, read_file_info, write_file_info};

pub use craft_metadata::xmp_templates::MAX_TEMPLATE_BYTES;
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
type Namespaces = BTreeMap<String, String>;

fn error(message: impl Into<String>) -> EngineError {
    EngineError::Other(format!("Metadata template: {}", message.into()))
}

fn scope(element: &El, inherited: &Namespaces) -> Namespaces {
    let mut scope = inherited.clone();
    scope.extend(element.ns_decls().map(|(prefix, uri)| (prefix.to_owned(), uri.to_owned())));
    scope
}

fn expanded(name: &str, namespaces: &Namespaces, attribute: bool) -> Result<(String, String)> {
    let (prefix, local) = name.split_once(':').unwrap_or(("", name));
    let uri = if prefix == "xml" {
        craft_xml::XML_NS.to_owned()
    } else if prefix.is_empty() && attribute {
        String::new()
    } else {
        namespaces.get(prefix).cloned().filter(|uri| !uri.is_empty()).ok_or_else(|| error("a property has no namespace"))?
    };
    Ok((uri, local.to_owned()))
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

pub(super) fn basic_fields(source: &str) -> Result<Value> {
    Ok(super::read_basic_fields(Some(&basic_packet(&parse(source)?, false)?)))
}

/// Apply Basic edits only to the document subject's editable properties. The legacy text
/// writer sees a Basic-only packet, so it cannot remove same-spelled opaque descendants.
pub(super) fn write_basic(source: Option<&str>, fields: &Value) -> Result<String> {
    let packet = parse(source.unwrap_or(EMPTY_PACKET))?;
    let basic = basic_packet(&packet, true)?;
    let fields = changed_fields(&super::read_basic_fields(Some(&basic)), fields);
    let written = write_file_info(Some(&basic), &Value::Object(fields));
    packet.replace_selected(&written, editable).map_err(|why| error(why.to_string()))
}

/// Ordinary edits retain the original packet's lexical envelope and all untouched properties.
/// Unsupported imported packets keep the pre-template writer's policy; a supported write error
/// is propagated instead of falling back after a partial attempt.
pub(super) fn write_existing(source: Option<&str>, fields: &Value) -> Result<String> {
    let Some(source) = source else { return Ok(write_file_info(None, fields)) };
    let Ok((packet, basic)) = parse(source).and_then(|packet| basic_packet(&packet, false).map(|basic| (packet, basic))) else {
        return Ok(write_file_info(Some(source), fields));
    };
    let subject = packet.subject();
    let current = super::read_basic_fields(Some(&basic));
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
            Some((uri.to_owned(), local.to_owned()))
        })
        .collect();
    struct Open {
        namespaces: Namespaces,
        rdf: bool,
        description: bool,
        document: bool,
        property: bool,
        remove: Option<usize>,
    }
    let mut stack: Vec<Open> = Vec::new();
    let mut removals = Vec::new();
    let mut first_named_description = None;
    // Event spans start after a UTF-8 BOM. Translate them back to the stored packet's bytes.
    let utf8 = source.strip_prefix('\u{feff}').unwrap_or(source);
    let offset = source.len() - utf8.len();
    let mut events = craft_xml::Options::default().strict().events(utf8.as_bytes());
    while let Some(event) = events.next().map_err(|why| error(why.to_string()))? {
        let span = events.span();
        let span = span.start + offset..span.end + offset;
        match event {
            craft_xml::Event::Start { name, attrs } => {
                let element = El { name, attrs, children: Vec::new() };
                let empty = Namespaces::new();
                let namespaces = scope(&element, stack.last().map_or(&empty, |open| &open.namespaces));
                let property = stack.last().is_some_and(|open| open.property || open.description);
                // The accepted property parser treats descendants as opaque XML. Keep their scope/nesting,
                // including xmlns="", without interpreting their names as new RDF property boundaries.
                let name = if stack.last().is_some_and(|open| open.property) { None } else { Some(expanded(&element.name, &namespaces, false)?) };
                let rdf = !property && name.as_ref().is_some_and(|(uri, local)| uri == RDF && local == "RDF");
                let description =
                    !property && stack.last().is_some_and(|open| open.rdf) && name.as_ref().is_some_and(|(uri, local)| uri == RDF && local == "Description");
                let about = element
                    .attrs
                    .iter()
                    .find_map(|(name, value)| (expanded(name, &namespaces, true).ok() == Some((RDF.to_owned(), "about".to_owned()))).then_some(value.as_str()));
                let document = description && about.unwrap_or_default() == subject;
                if document {
                    // Keep the edited subject ahead of siblings even if its last property moves.
                    // All removals begin inside this description or later, so this offset stays valid.
                    if !subject.is_empty() {
                        first_named_description.get_or_insert(span.start);
                    }
                    let tag = source.get(span.clone()).ok_or_else(|| error("invalid XML span"))?;
                    for (name, _) in &element.attrs {
                        if expanded(name, &namespaces, true).is_ok_and(|key| keys.contains(&key))
                            && let Some((start, end, _)) = super::find_attr(tag, name)
                        {
                            removals.push(span.start + start..span.start + end);
                        }
                    }
                }
                let remove = (stack.last().is_some_and(|open| open.document) && name.as_ref().is_some_and(|name| keys.contains(name))).then_some(span.start);
                stack.push(Open { namespaces, rdf, description, document, property, remove });
            }
            craft_xml::Event::End { .. } => {
                let open = stack.pop().ok_or_else(|| error("invalid XML nesting"))?;
                if let Some(start) = open.remove {
                    removals.push(start..span.end);
                }
            }
            _ => {}
        }
    }
    removals.sort_unstable_by_key(|span| span.start);
    let mut end = 0;
    for span in &removals {
        // The XML reader reports UTF-8 byte spans. Check every boundary and disjoint ordering
        // before changing the string, so malformed offsets cannot panic or remove other data.
        if span.start < end || source.get(span.clone()).is_none() {
            return Err(error("invalid or overlapping XML spans"));
        }
        end = span.end;
    }
    let generated = write_file_info(None, &Value::Object(changed));
    validate_template(&generated)?;
    let mut body = String::new();
    if let Some((start, end, _)) = super::find_element(&generated, "rdf:Description") {
        // Keep the Basic writer's child spelling and Description-level declarations. The
        // fragment leaves its generated RDF parent, so give it that parent's RDF binding.
        let fragment = generated.get(start..end).ok_or_else(|| error("invalid generated XML span"))?;
        let rest = fragment.strip_prefix("<rdf:Description rdf:about=\"\"").ok_or_else(|| error("invalid generated description"))?;
        let about = super::xml_escape(subject).replace('\r', "&#13;").replace('\n', "&#10;").replace('\t', "&#9;");
        body = format!("<rdf:Description xmlns:rdf=\"{RDF}\" rdf:about=\"{about}\"{rest}");
        validate_template(&format!("<rdf:RDF xmlns:rdf=\"{RDF}\">{body}</rdf:RDF>"))?;
    }
    let mut output = source.to_owned();
    for span in removals.into_iter().rev() {
        output.replace_range(span, "");
    }
    let (at, _, _) = super::rdf_end_scan(&output).ok_or_else(|| error("the RDF insertion site changed"))?;
    let at = first_named_description.unwrap_or(at);
    if !output.is_char_boundary(at) {
        return Err(error("invalid XML insertion span"));
    }
    output.insert_str(at, &body);
    validate_template(&output)?;
    Ok(output)
}

fn text<'a>(value: &'a Value, key: &str) -> Result<Option<&'a str>> {
    value.get(key).map(|v| v.as_str().ok_or_else(|| error(format!("{key} must be text")))).transpose()
}

fn current_packet(session: &Session, operation: &Value) -> Result<String> {
    let document = &session.active().ok_or(EngineError::NoDocument)?.doc;
    let base = text(operation, "base")?.or(document.metadata.xmp.as_deref());
    let base = base
        .filter(|base| !base.trim().is_empty())
        .map(|base| merge_template(base, base, "replaceAll"))
        .transpose()
        .map_err(|why| error(format!("cannot use the existing metadata as a template ({why})")))?;
    let fields = operation.get("fields").cloned().unwrap_or_else(|| json!({}));
    if !fields.is_object() {
        return Err(error("fields must be an object"));
    }
    let packet = write_basic(base.as_deref(), &fields)?;
    validate_template(&packet)?;
    Ok(packet)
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
            Ok(json!({"fields":read_file_info(Some(&packet)),"packet":packet}))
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
        if !entry.file_type().map_err(|why| error(why.to_string()))?.is_file() {
            continue;
        }
        let path = entry.path();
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
