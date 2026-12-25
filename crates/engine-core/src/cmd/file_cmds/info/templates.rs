//! File Info template operations edit packets, not the active document.
use std::collections::BTreeMap;

use craft_xml::{El, Node};
use serde_json::{Value, json};

use super::{EngineError, Result, Session, read_file_info, write_file_info};

pub const MAX_TEMPLATE_BYTES: usize = 4 * 1024 * 1024;
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const MAX_PROPERTIES: usize = 8192;
type Namespaces = BTreeMap<String, String>;
type PropertyKey = (String, String, String);

struct Property {
    key: PropertyKey,
    element: El,
}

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

fn bind_namespaces(element: &mut El, namespaces: &Namespaces) {
    for (prefix, uri) in namespaces {
        let name = if prefix.is_empty() { "xmlns".to_owned() } else { format!("xmlns:{prefix}") };
        if !element.has_attr(&name) {
            element.set_attr(&name, uri);
        }
    }
}

fn properties(
    element: &El,
    inherited: &Namespaces,
    parent_is_rdf: bool,
    output: &mut Vec<Property>,
    bytes: &mut usize,
    depth: usize,
    subjects: &mut std::collections::BTreeSet<String>,
) -> Result<()> {
    if depth > 64 {
        return Err(error("the packet is nested too deeply"));
    }
    let namespaces = scope(element, inherited);
    let name = expanded(&element.name, &namespaces, false)?;
    if parent_is_rdf && name != (RDF.to_owned(), "Description".to_owned()) {
        return Err(error("this packet uses an unsupported RDF subject"));
    }
    if parent_is_rdf && name == (RDF.to_owned(), "Description".to_owned()) {
        let subject = element
            .attrs
            .iter()
            .find_map(|(name, value)| (expanded(name, &namespaces, true).ok() == Some((RDF.to_owned(), "about".to_owned()))).then(|| value.clone()))
            .unwrap_or_default();
        subjects.insert(subject.clone());
        for (name, value) in &element.attrs {
            if name == "xmlns" || name.starts_with("xmlns:") {
                continue;
            }
            let (uri, local) = expanded(name, &namespaces, true)?;
            if uri == craft_xml::XML_NS {
                return Err(error("this RDF description uses an unsupported XML context"));
            }
            if uri == RDF {
                if local != "about" {
                    return Err(error("this RDF description uses an unsupported subject form"));
                }
                continue;
            }
            let mut property = El::new(name).with_text(value);
            bind_namespaces(&mut property, &namespaces);
            push_property(output, bytes, Property { key: (subject.clone(), uri, local), element: property })?;
        }
        for child in element.elements() {
            let own = scope(child, &namespaces);
            let (uri, local) = expanded(&child.name, &own, false)?;
            let mut property = child.clone();
            bind_namespaces(&mut property, &own);
            push_property(output, bytes, Property { key: (subject.clone(), uri, local), element: property })?;
        }
        if output.len() > MAX_PROPERTIES {
            return Err(error("the packet has too many properties"));
        }
    } else {
        // Rebuilding descriptions drops their ancestors. Do not silently discard inherited
        // language/base/space semantics, which can change relative RDF values.
        if element.attrs.iter().any(|(name, _)| expanded(name, &namespaces, true).is_ok_and(|(uri, _)| uri == craft_xml::XML_NS)) {
            return Err(error("this packet uses an unsupported inherited XML context"));
        }
        let is_rdf = name == (RDF.to_owned(), "RDF".to_owned());
        for child in element.elements() {
            properties(child, &namespaces, is_rdf, output, bytes, depth + 1, subjects)?;
        }
    }
    Ok(())
}

fn push_property(output: &mut Vec<Property>, bytes: &mut usize, property: Property) -> Result<()> {
    // Namespace inheritance can duplicate input strings; charge that expanded representation,
    // not just the original file bytes, before retaining another property.
    let cost =
        property.element.to_xml().len().checked_add(property.key.0.len()).and_then(|n| n.checked_add(256)).ok_or_else(|| error("the packet is too large"))?;
    let total = bytes.checked_add(cost).filter(|total| *total <= MAX_TEMPLATE_BYTES).ok_or_else(|| error("the expanded packet exceeds 4 MiB"))?;
    if output.len() >= MAX_PROPERTIES {
        return Err(error("the packet has too many properties"));
    }
    *bytes = total;
    output.push(property);
    Ok(())
}

fn editable_property(key: &PropertyKey) -> bool {
    matches!(
        (key.1.as_str(), key.2.as_str()),
        ("http://purl.org/dc/elements/1.1/", "title" | "creator" | "description" | "subject" | "rights")
            | ("http://ns.adobe.com/photoshop/1.0/", "AuthorsPosition")
            | ("http://ns.adobe.com/xap/1.0/rights/", "Marked" | "WebStatement")
    )
}

fn parse(packet: &str) -> Result<Vec<Property>> {
    parse_with_subject(packet).map(|(properties, _)| properties)
}

fn parse_with_subject(packet: &str) -> Result<(Vec<Property>, String)> {
    if packet.trim().is_empty() || packet.len() > MAX_TEMPLATE_BYTES {
        return Err(error("the XMP packet is empty or exceeds 4 MiB"));
    }
    let limits =
        craft_xml::Limits { max_input: MAX_TEMPLATE_BYTES, max_depth: 64, max_nodes: 32768, max_elements: 16384, max_attrs: 256, max_attrs_total: 32768 };
    let options = craft_xml::Options { doctype: craft_xml::Doctype::Reject, ..craft_xml::Options::default() }.strict().with_limits(limits);
    let raw = options.parse(packet.as_bytes()).map_err(|why| error(why.to_string()))?;
    let mut uris = std::collections::BTreeSet::new();
    for element in std::iter::once(&raw).chain(raw.descendants()) {
        uris.extend(element.ns_decls().filter(|(_, uri)| !uri.is_empty()).map(|(_, uri)| uri.to_owned()));
    }
    if uris.len() > 64 || uris.iter().map(String::len).sum::<usize>() > 8192 {
        return Err(error("the packet declares too many namespaces"));
    }
    let mut original = Vec::new();
    let mut subjects = std::collections::BTreeSet::new();
    properties(&raw, &Namespaces::new(), false, &mut original, &mut 0, 0, &mut subjects)?;
    let bindings: Vec<_> = uris
        .into_iter()
        .enumerate()
        .map(|(index, uri)| {
            let prefix = match uri.as_str() {
                RDF => "rdf".to_owned(),
                craft_xml::XML_NS => "xml".to_owned(),
                "adobe:ns:meta/" => "x".to_owned(),
                "http://purl.org/dc/elements/1.1/" => "dc".to_owned(),
                "http://ns.adobe.com/photoshop/1.0/" => "photoshop".to_owned(),
                "http://ns.adobe.com/xap/1.0/rights/" => "xmpRights".to_owned(),
                "http://ns.adobe.com/xap/1.0/" => "xmp".to_owned(),
                _ => format!("templateNs{index}"),
            };
            (prefix, uri)
        })
        .collect();
    let names: Vec<_> = bindings.iter().map(|(prefix, uri)| (prefix.as_str(), uri.as_str())).collect();
    let canonical = craft_xml::Canonical::new(&names);
    let options = craft_xml::Options { doctype: craft_xml::Doctype::Reject, ..craft_xml::Options::canonical(&canonical) }.strict().with_limits(limits);
    let mut root = options.parse(packet.as_bytes()).map_err(|why| error(why.to_string()))?;
    for (prefix, uri) in &bindings {
        root.set_attr(&format!("xmlns:{prefix}"), uri);
    }
    // Only an RDF packet is a template; arbitrary well-formed XML must not clear metadata.
    fn has_rdf(node: &El, parent: &Namespaces, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let own = scope(node, parent);
        expanded(&node.name, &own, false).ok() == Some((RDF.to_owned(), "RDF".to_owned())) || node.elements().any(|child| has_rdf(child, &own, depth + 1))
    }
    if !has_rdf(&root, &Namespaces::new(), 0) {
        return Err(error("the file is not an XMP RDF packet"));
    }
    let mut result = Vec::new();
    properties(&root, &Namespaces::new(), false, &mut result, &mut 0, 0, &mut std::collections::BTreeSet::new())?;
    if result.len() != original.len() {
        return Err(error("the packet's property context could not be retained"));
    }
    for (property, original) in result.iter_mut().zip(original) {
        if property.key != original.key {
            return Err(error("the packet's property context could not be retained"));
        }
        if !editable_property(&property.key) {
            // Extension values can contain QNames whose schemas we do not know. Keep their
            // original El and namespace scope, including nested shadowing, instead of guessing
            // which strings need rewriting when the editable fields use canonical prefixes.
            property.element = original.element;
        }
    }
    // An empty or opaque sibling description must not hide the document's Basic fields.
    // Prefer the default subject when it has Basic properties, then the first one with any.
    let subject = if subjects.len() == 1 {
        subjects.pop_first().unwrap_or_default()
    } else if result.iter().any(|property| basic(property, "")) {
        String::new()
    } else {
        result.iter().find(|property| editable_property(&property.key)).map(|property| property.key.0.clone()).unwrap_or_default()
    };
    Ok((result, subject))
}

/// Validate a complete packet before it can replace document metadata.
pub fn validate_template(packet: &str) -> Result<()> {
    parse(packet).map(|_| ())
}

fn list_kind(property: &El) -> Option<(usize, Namespaces)> {
    let namespaces = scope(property, &Namespaces::new());
    property.children.iter().enumerate().find_map(|(index, node)| {
        let Node::El(element) = node else { return None };
        let own = scope(element, &namespaces);
        let (uri, local) = expanded(&element.name, &own, false).ok()?;
        (uri == RDF && matches!(local.as_str(), "Seq" | "Bag")).then_some((index, own))
    })
}

fn append_list(existing: &mut El, incoming: &El) -> bool {
    let Some((old_index, _)) = list_kind(existing) else { return false };
    let Some((new_index, bindings)) = list_kind(incoming) else { return false };
    let Some(Node::El(new_list)) = incoming.children.get(new_index) else { return false };
    let Some(Node::El(old_list)) = existing.children.get_mut(old_index) else { return false };
    for child in &new_list.children {
        let mut child = child.clone();
        if let Node::El(element) = &mut child {
            bind_namespaces(element, &bindings);
        }
        old_list.children.push(child);
    }
    true
}

/// Merge properties by namespace URI and local name; Seq/Bag append preserves existing entries.
pub fn merge_template(base: &str, template: &str, mode: &str) -> Result<String> {
    let incoming = parse(template)?;
    if !matches!(mode, "replaceAll" | "replaceMatching" | "append") {
        return Err(error("unknown import mode"));
    }
    let (mut merged, subject) = if mode == "replaceAll" { Default::default() } else { parse_with_subject(base)? };
    // A single-subject template describes the receiving document. Preserve explicit
    // relationships in multi-subject templates and keep Replace All independent of the base.
    let retarget = mode != "replaceAll" && incoming.first().is_some_and(|first| incoming.iter().all(|p| p.key.0 == first.key.0));
    let mut expanded = 0usize;
    for mut property in incoming {
        if retarget {
            expanded =
                expanded.checked_add(subject.len()).filter(|size| *size <= MAX_TEMPLATE_BYTES).ok_or_else(|| error("the expanded packet exceeds 4 MiB"))?;
            property.key.0.clone_from(&subject);
        }
        if mode == "append"
            && let Some(existing) = merged.iter_mut().find(|old| old.key == property.key)
            && append_list(&mut existing.element, &property.element)
        {
            continue;
        }
        merged.retain(|old| old.key != property.key);
        merged.push(property);
    }
    if mode != "replaceAll" && !subject.is_empty() {
        // Replacing a property must not promote a later sibling to the document subject.
        merged.sort_by_key(|property| property.key.0 != subject);
    }
    let packet = packet(merged);
    validate_template(&packet)?;
    Ok(packet)
}

fn packet(properties: impl IntoIterator<Item = Property>) -> String {
    let mut rdf = El::new("rdf:RDF").with_attr("xmlns:rdf", RDF);
    for Property { key: (subject, _, _), element } in properties {
        // Separate descriptions keep each property's inherited namespace bindings independent.
        rdf.push(El::new("rdf:Description").with_attr("rdf:about", subject).with_child(element));
    }
    El::new("x:xmpmeta").with_attr("xmlns:x", "adobe:ns:meta/").with_child(rdf).to_xml()
}

fn basic(property: &Property, subject: &str) -> bool {
    property.key.0 == subject && editable_property(&property.key)
}

fn changed_fields(current: &Value, fields: &Value) -> serde_json::Map<String, Value> {
    current
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, old)| fields.get(key).filter(|value| !super::unchanged_file_info_value(key, value, old)).map(|value| (key.clone(), value.clone())))
        .collect()
}

pub(super) fn basic_fields(source: &str) -> Result<Value> {
    let (properties, subject) = parse_with_subject(source)?;
    let basic = packet(properties.into_iter().filter(|property| basic(property, &subject)));
    Ok(super::read_basic_fields(Some(&basic)))
}

/// Apply Basic edits only to the document subject's editable properties. The legacy text
/// writer sees a Basic-only packet, so it cannot remove same-spelled opaque descendants.
pub(super) fn write_basic(source: Option<&str>, fields: &Value) -> Result<String> {
    let (mut properties, subject) = source.map(parse_with_subject).transpose()?.unwrap_or_default();
    let editable = packet(properties.iter().filter(|property| basic(property, &subject)).map(|property| {
        let (_, uri, local) = &property.key;
        Property { key: (String::new(), uri.clone(), local.clone()), element: property.element.clone() }
    }));
    let fields = changed_fields(&super::read_basic_fields(Some(&editable)), fields);
    let written = write_file_info(Some(&editable), &Value::Object(fields));
    let replacements = parse(&written)?;
    properties.retain(|property| !basic(property, &subject));
    properties.extend(replacements.into_iter().map(|mut property| {
        property.key.0.clone_from(&subject);
        property
    }));
    if !subject.is_empty() {
        properties.sort_by_key(|property| property.key.0 != subject);
    }
    let packet = packet(properties);
    validate_template(&packet)?;
    Ok(packet)
}

/// Ordinary edits retain the original packet's lexical envelope and all untouched properties.
/// Unsupported imported packets keep the pre-template writer's policy; a supported write error
/// is propagated instead of falling back after a partial attempt.
pub(super) fn write_existing(source: Option<&str>, fields: &Value) -> Result<String> {
    let Some(source) = source else { return Ok(write_file_info(None, fields)) };
    let (properties, subject) = match parse_with_subject(source) {
        Ok(parsed) => parsed,
        Err(_) => return Ok(write_file_info(Some(source), fields)),
    };
    let current = super::read_basic_fields(Some(&packet(properties.into_iter().filter(|property| basic(property, &subject)))));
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
        let about = super::xml_escape(&subject).replace('\r', "&#13;").replace('\n', "&#10;").replace('\t', "&#9;");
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
