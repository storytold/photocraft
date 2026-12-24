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

pub(super) fn basic_fields(source: &str) -> Result<Value> {
    Ok(super::read_basic_fields(Some(&basic_packet(&parse(source)?, false)?)))
}

/// Apply Basic edits only to the packet's own editable properties. The legacy text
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
    let Ok(basic) = parse(source).and_then(|packet| basic_packet(&packet, false)) else {
        return Ok(write_file_info(Some(source), fields));
    };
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
            Some((uri, local))
        })
        .collect();
    let replacement = write_file_info(None, &Value::Object(changed));
    xmp_templates::edit_in_place(source, &keys, &replacement, editable).map_err(|why| error(why.to_string()))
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
