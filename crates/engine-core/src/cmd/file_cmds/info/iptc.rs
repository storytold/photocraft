//! IPTC Core XMP properties and their source ranges in File Info's existing packet.
//!
//! Property names and RDF types follow the IPTC Photo Metadata Standard, sections 7 and 8.1:
//! https://iptc.org/std/photometadata/specification/IPTC-PhotoMetadata-2025.1.html

use std::ops::Range;

use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Map, Value, json};

use super::{INFO_FIELDS, RDF_NS, info_description, xml_escape};

pub(super) const IPTC_NS: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
const PHOTOSHOP_NS: &str = "http://ns.adobe.com/photoshop/1.0/";
const RIGHTS_NS: &str = "http://ns.adobe.com/xap/1.0/rights/";
const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Date,
    Bag,
    Seq,
    Alt,
    // The contact channels are XMP Text values and may contain a delimited list.
    ContactList,
}

impl Kind {
    pub(super) fn is_list(self) -> bool {
        matches!(self, Self::Bag | Self::Seq | Self::ContactList)
    }
}

type Field = (&'static str, &'static str, &'static str, Kind);
use Kind::{Alt, Bag, ContactList, Date, Seq, Text};

const IMAGE_FIELDS: &[Field] = &[
    ("dateCreated", "photoshop", "DateCreated", Date),
    ("intellectualGenre", "Iptc4xmpCore", "IntellectualGenre", Text),
    ("sceneCodes", "Iptc4xmpCore", "Scene", Bag),
    ("sublocation", "Iptc4xmpCore", "Location", Text),
    ("city", "photoshop", "City", Text),
    ("state", "photoshop", "State", Text),
    ("country", "photoshop", "Country", Text),
    ("countryCode", "Iptc4xmpCore", "CountryCode", Text),
    ("headline", "photoshop", "Headline", Text),
    ("altText", "Iptc4xmpCore", "AltTextAccessibility", Alt),
    ("extendedDescription", "Iptc4xmpCore", "ExtDescrAccessibility", Alt),
    ("subjectCodes", "Iptc4xmpCore", "SubjectCode", Bag),
    ("descriptionWriter", "photoshop", "CaptionWriter", Text),
    ("transmissionReference", "photoshop", "TransmissionReference", Text),
    ("instructions", "photoshop", "Instructions", Text),
    ("creditLine", "photoshop", "Credit", Text),
    ("source", "photoshop", "Source", Text),
    ("rightsUsageTerms", "xmpRights", "UsageTerms", Alt),
];

const CONTACT_FIELDS: &[Field] = &[
    ("contactAddress", "Iptc4xmpCore", "CiAdrExtadr", Text),
    ("contactCity", "Iptc4xmpCore", "CiAdrCity", Text),
    ("contactState", "Iptc4xmpCore", "CiAdrRegion", Text),
    ("contactPostalCode", "Iptc4xmpCore", "CiAdrPcode", Text),
    ("contactCountry", "Iptc4xmpCore", "CiAdrCtry", Text),
    ("contactPhones", "Iptc4xmpCore", "CiTelWork", ContactList),
    ("contactEmails", "Iptc4xmpCore", "CiEmailWork", ContactList),
    ("contactWebsites", "Iptc4xmpCore", "CiUrlWork", ContactList),
];

pub(super) fn fields() -> impl Iterator<Item = &'static Field> {
    CONTACT_FIELDS.iter().chain(IMAGE_FIELDS)
}

fn basic_fields() -> impl Iterator<Item = Field> {
    INFO_FIELDS.into_iter().filter_map(|(key, name, shape)| {
        let (prefix, local) = name.split_once(':')?;
        let kind = match shape {
            "Bag" => Bag,
            "Seq" => Seq,
            "Alt" => Alt,
            _ => Text,
        };
        Some((key, prefix, local, kind))
    })
}

pub(super) fn parse(packet: &str) -> Option<Document<'_>> {
    let doc = Document::parse_with_options(packet, ParsingOptions { nodes_limit: 100_000, ..Default::default() }).ok()?;
    rdf(&doc)?;
    Some(doc)
}

fn namespace(prefix: &str) -> &str {
    match prefix {
        "photoshop" => PHOTOSHOP_NS,
        "xmpRights" => RIGHTS_NS,
        "dc" => DC_NS,
        _ => IPTC_NS,
    }
}

fn rdf_roots<'a, 'x>(doc: &'a Document<'x>) -> impl Iterator<Item = Node<'a, 'x>> {
    let root = doc.root_element();
    let root_is_rdf = root.has_tag_name((RDF_NS, "RDF"));
    root_is_rdf.then_some(root).into_iter().chain(root.children().filter(move |n| !root_is_rdf && n.has_tag_name((RDF_NS, "RDF"))))
}

fn rdf<'a, 'x>(doc: &'a Document<'x>) -> Option<Node<'a, 'x>> {
    rdf_roots(doc).last()
}

fn descriptions<'a, 'x>(doc: &'a Document<'x>) -> impl Iterator<Item = Node<'a, 'x>> {
    rdf_roots(doc).flat_map(|n| n.children().filter(|d| d.has_tag_name((RDF_NS, "Description"))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DocumentSubject<'a> {
    About(&'a str),
    Legacy,
    Empty,
    Ambiguous,
}

fn eligible_about(node: Node<'_, '_>) -> bool {
    node.attribute((RDF_NS, "ID")).is_none() && node.attribute((RDF_NS, "nodeID")).is_none()
}

fn document_about<'a, 'x: 'a>(node: Node<'a, 'x>) -> Option<&'a str> {
    // Some older packets spelled the empty document marker without an attribute prefix.
    // Do not treat a nonempty unqualified attribute as an RDF resource identifier.
    node.attribute((RDF_NS, "about")).or_else(|| node.attribute("about").filter(|value| value.is_empty()))
}

fn subject<'a, 'x: 'a>(doc: &'a Document<'x>) -> DocumentSubject<'a> {
    let mut named = None;
    let mut ambiguous = false;
    let mut bare = false;
    for node in descriptions(doc) {
        if !eligible_about(node) {
            ambiguous = true;
            continue;
        }
        match document_about(node) {
            Some("") => return DocumentSubject::About(""),
            Some(uri) => {
                ambiguous |= named.is_some_and(|prior| prior != uri);
                named = Some(uri);
            }
            None => bare = true,
        }
    }
    if bare {
        DocumentSubject::Legacy
    } else if ambiguous {
        DocumentSubject::Ambiguous
    } else {
        named.map_or(DocumentSubject::Empty, DocumentSubject::About)
    }
}

pub(super) fn ambiguous_subject(doc: &Document<'_>) -> bool {
    subject(doc) == DocumentSubject::Ambiguous
}

fn document_descriptions<'a, 'x: 'a>(doc: &'a Document<'x>) -> impl Iterator<Item = Node<'a, 'x>> {
    let selected = subject(doc);
    descriptions(doc).filter(move |&node| {
        eligible_about(node)
            && match selected {
                DocumentSubject::About(uri) => document_about(node) == Some(uri),
                DocumentSubject::Legacy => document_about(node).is_none(),
                DocumentSubject::Empty | DocumentSubject::Ambiguous => false,
            }
    })
}

fn contacts<'a, 'x: 'a>(owners: impl Iterator<Item = Node<'a, 'x>>) -> impl Iterator<Item = Node<'a, 'x>> {
    owners
        .flat_map(|d| d.children().filter(|n| n.has_tag_name((IPTC_NS, "CreatorContactInfo"))))
        .map(|n| n.children().find(|c| c.has_tag_name((RDF_NS, "Description"))).unwrap_or(n))
}

// Keep the selected subject when appending a split description. For a legacy packet an
// empty-about split would shadow its existing bare descriptions on the next read.
pub(super) fn split_description(doc: &Document<'_>, body: &str, rdf_bound: bool) -> String {
    let description = info_description(body, rdf_bound);
    match subject(doc) {
        DocumentSubject::About(uri) if !uri.is_empty() => {
            let uri = xml_escape(uri).replace('\n', "&#10;").replace('\t', "&#9;").replace('\r', "&#13;");
            description.replacen("rdf:about=\"\"", &format!("rdf:about=\"{uri}\""), 1)
        }
        DocumentSubject::Legacy => description.replacen(" rdf:about=\"\"", "", 1),
        _ => description,
    }
}

fn node_text(node: Node<'_, '_>) -> String {
    node.children().filter(Node::is_text).filter_map(|n| n.text()).collect::<String>()
}

fn alternate<'a, 'x>(node: Node<'a, 'x>) -> Option<Node<'a, 'x>> {
    node.children().find(|n| n.has_tag_name((RDF_NS, "Alt")))
}

fn list_items<'a, 'x>(node: Node<'a, 'x>) -> impl Iterator<Item = Node<'a, 'x>> {
    node.children().filter(|c| c.has_tag_name((RDF_NS, "li")))
}

fn default_language(node: Node<'_, '_>) -> bool {
    node.attribute((XML_NS, "lang")).is_some_and(|lang| lang.eq_ignore_ascii_case("x-default"))
}

pub(super) fn input_list(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => text.split([';', ',']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
        Value::Array(values) => values.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

/// Validate a File Info Date Created value and convert it to its XMP text form.
pub fn normalize_date(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return Some(String::new());
    }
    let (date, time) = value.split_once(['T', ' ']).map_or((value, None), |(d, t)| (d, Some(t)));
    let date = date.replace('/', "-");
    // Chrono otherwise accepts short years in complete dates and silently pads them.
    let year = date.split('-').next()?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match time {
        Some(time) => {
            let stamp = format!("{date}T{time}");
            if chrono::DateTime::parse_from_rfc3339(&stamp).is_ok() {
                return Some(stamp);
            }
            // Validate a minute-precision XMP date with a zone without storing invented seconds.
            if let Some((clock, zone)) = time.split_at_checked(5)
                && matches!(zone.as_bytes(), [b'Z'] | [b'+' | b'-', _, _, b':', _, _])
                && chrono::DateTime::parse_from_rfc3339(&format!("{date}T{clock}:00{zone}")).is_ok()
            {
                return Some(stamp);
            }
            // XMP allows an unknown zone. Preserve the supplied precision without inventing one.
            if time.len() == 5
                && let Ok(local) = chrono::NaiveDateTime::parse_from_str(&stamp, "%Y-%m-%dT%H:%M")
            {
                return Some(local.format("%Y-%m-%dT%H:%M").to_string());
            }
            chrono::NaiveDateTime::parse_from_str(&stamp, "%Y-%m-%dT%H:%M:%S%.f").ok().map(|d| d.format("%Y-%m-%dT%H:%M:%S%.f").to_string())
        }
        None if date.len() == 4 => Some(date),
        None if date.len() == 7 => chrono::NaiveDate::parse_from_str(&format!("{date}-01"), "%Y-%m-%d").ok().map(|_| date),
        None => chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok().map(|d| d.format("%Y-%m-%d").to_string()),
    }
}

fn node_value(kind: Kind, node: Node<'_, '_>) -> Value {
    match kind {
        Bag | Seq => node
            .children()
            .find(|n| n.has_tag_name((RDF_NS, "Seq")) || n.has_tag_name((RDF_NS, "Bag")))
            .map(|list| json!(list_items(list).map(node_text).collect::<Vec<_>>()))
            .unwrap_or_else(|| json!(input_list(&json!(node_text(node))))),
        Alt => {
            let value = alternate(node).and_then(|alt| list_items(alt).find(|&n| default_language(n)).or_else(|| list_items(alt).next()));
            json!(node_text(value.unwrap_or(node)))
        }
        ContactList => json!(input_list(&json!(node_text(node)))),
        _ => json!(node_text(node)),
    }
}

fn present_field<'a, 'x: 'a>(field: Field, mut owners: impl Iterator<Item = Node<'a, 'x>>) -> Option<Value> {
    let (_, prefix, local, kind) = field;
    let name = (namespace(prefix), local);
    owners.find_map(|owner| {
        owner
            .children()
            .find(|n| n.has_tag_name(name))
            .map(|n| node_value(kind, n))
            .or_else(|| owner.attribute(name).map(|raw| if kind.is_list() { json!(input_list(&json!(raw))) } else { json!(raw) }))
    })
}

fn field_value<'a, 'x: 'a>(field: Field, owners: impl Iterator<Item = Node<'a, 'x>>) -> Value {
    present_field(field, owners).unwrap_or_else(|| if field.3.is_list() { json!([]) } else { json!("") })
}

fn display_seq(value: &Value) -> String {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")
}

pub(super) fn stored_date(doc: &Document<'_>) -> Option<Value> {
    let field = IMAGE_FIELDS.iter().find(|field| field.3 == Date)?;
    present_field(*field, document_descriptions(doc))
}

pub(super) fn read(packet: &str, out: &mut Map<String, Value>) {
    let doc = parse(packet);
    // Keep the legacy Basic values used by print and export when no document subject
    // can be selected. Ambiguous packets remain read-only, including for IPTC fields.
    if let Some(doc) = &doc
        && !ambiguous_subject(doc)
    {
        for field in basic_fields() {
            let value = field_value(field, document_descriptions(doc));
            let value = if field.3 == Seq { json!(display_seq(&value)) } else { value };
            out.insert(field.0.into(), value);
        }
    }
    for &field in IMAGE_FIELDS {
        out.insert(field.0.into(), field_value(field, doc.iter().flat_map(document_descriptions)));
    }
    for &field in CONTACT_FIELDS {
        out.insert(field.0.into(), field_value(field, contacts(doc.iter().flat_map(document_descriptions))));
    }
}

type Edit = (Range<usize>, String);

fn insert_children(packet: &str, node: Node<'_, '_>, children: String, edits: &mut Vec<Edit>) {
    let range = node.range();
    let raw = &packet[range.clone()];
    if let Some(open) = raw.strip_suffix("/>") {
        let name = open[1..].split_ascii_whitespace().next().unwrap_or_default();
        edits.push((range.end - 2..range.end, format!(">{children}</{name}>")));
    } else if let Some(end) = raw.rfind("</") {
        let at = range.start + end;
        edits.push((at..at, children));
    }
}

pub(super) fn expand_empty_rdf(packet: &str) -> Option<String> {
    let doc = parse(packet)?;
    let rdf = rdf(&doc)?;
    if !packet[rdf.range()].ends_with("/>") {
        return None;
    }
    let mut edits = Vec::new();
    insert_children(packet, rdf, String::new(), &mut edits);
    let (range, replacement) = edits.pop()?;
    let mut expanded = packet.to_owned();
    expanded.replace_range(range, &replacement);
    Some(expanded)
}

fn xml_text(text: &str) -> String {
    xml_escape(text).replace('\r', "&#13;")
}

fn property_xml(field: Field, value: &Value) -> String {
    let (_, prefix, local, kind) = field;
    let content = match kind {
        Bag | Seq => {
            let items = input_list(value);
            if items.is_empty() {
                return String::new();
            }
            let list: String = items.iter().map(|s| format!("<rdf:li>{}</rdf:li>", xml_text(s))).collect();
            let container = if kind == Seq { "Seq" } else { "Bag" };
            format!("<rdf:{container}>{list}</rdf:{container}>")
        }
        ContactList => xml_text(&input_list(value).join("; ")),
        _ => {
            let text = xml_text(value.as_str().unwrap_or_default());
            if kind == Alt && !text.is_empty() { format!("<rdf:Alt><rdf:li xml:lang=\"x-default\">{text}</rdf:li></rdf:Alt>") } else { text }
        }
    };
    if content.is_empty() {
        return String::new();
    }
    // Contact children can be inserted inside a resource that uses another prefix.
    let bind = if CONTACT_FIELDS.contains(&field) { format!(" xmlns:{prefix}=\"{}\"", namespace(prefix)) } else { String::new() };
    format!("<{prefix}:{local}{bind}>{content}</{prefix}:{local}>\n")
}

/// Replace one default-language item in situ so regional variants and their qualifiers survive.
fn edit_alternate(packet: &str, node: Node<'_, '_>, value: &Value, edits: &mut Vec<Edit>) -> bool {
    let Some(alt) = alternate(node) else { return false };
    if list_items(alt).all(default_language) {
        return false;
    }
    let item = format!("<rdf:li xmlns:rdf=\"{RDF_NS}\" xml:lang=\"x-default\">{}</rdf:li>", xml_text(value.as_str().unwrap_or_default()));
    if let Some(default) = list_items(alt).find(|&n| default_language(n)) {
        edits.push((default.range(), item));
    } else {
        insert_children(packet, alt, item, edits);
    }
    true
}

fn update_field<'a, 'x: 'a>(packet: &str, field: Field, value: &Value, owners: impl Iterator<Item = Node<'a, 'x>> + Clone, edits: &mut Vec<Edit>) -> String {
    let (_, prefix, local, kind) = field;
    let stored = field_value(field, owners.clone());
    // A reply's joined creator text is ambiguous. An exact text round-trip is a
    // no-op, but an explicit array still compares and writes individual RDF items.
    if kind == Seq && value.as_str().is_some_and(|text| text == display_seq(&stored)) {
        return String::new();
    }
    let normalized = if kind.is_list() { json!(input_list(value)) } else { value.clone() };
    if stored == normalized {
        return String::new();
    }
    let name = (namespace(prefix), local);
    let mut retained_alt = false;
    for owner in owners {
        for old in owner.children().filter(|n| n.has_tag_name(name)) {
            if kind == Alt && !retained_alt && edit_alternate(packet, old, &normalized, edits) {
                retained_alt = true;
            } else {
                edits.push((old.range(), String::new()));
            }
        }
        if let Some(attr) = owner.attribute_node(name) {
            edits.push((attr.range(), String::new()));
        }
    }
    if retained_alt { String::new() } else { property_xml(field, value) }
}

/// Apply only the supplied IPTC values. Leave all unrelated source ranges untouched.
pub(super) fn write(packet: &mut String, values: &Value, shared_basic: bool) {
    if !fields().any(|field| values.get(field.0).is_some()) && !(shared_basic && basic_fields().any(|field| values.get(field.0).is_some())) {
        return;
    }
    let Some(doc) = parse(packet) else { return };
    if ambiguous_subject(&doc) {
        return;
    }
    let descriptions: Vec<_> = document_descriptions(&doc).collect();
    let mut edits = Vec::new();
    let mut additions = String::new();
    for field in IMAGE_FIELDS.iter().copied().chain(basic_fields().filter(|_| shared_basic)) {
        if let Some(value) = values.get(field.0) {
            additions.push_str(&update_field(packet, field, value, descriptions.iter().copied(), &mut edits));
        }
    }
    let owners: Vec<_> = contacts(descriptions.iter().copied()).collect();
    let compact = owners
        .first()
        .copied()
        .filter(|n| n.has_tag_name((IPTC_NS, "CreatorContactInfo")) && n.attribute((RDF_NS, "parseType")).is_none() && packet[n.range()].ends_with("/>"));
    let mut contact = String::new();
    let mut attributes = Vec::new();
    for &field in CONTACT_FIELDS {
        if let Some(value) = values.get(field.0) {
            let property = update_field(packet, field, value, owners.iter().copied(), &mut edits);
            if compact.is_some() && !property.is_empty() {
                let text = if field.3.is_list() { input_list(value).join("; ") } else { value.as_str().unwrap_or_default().to_owned() };
                attributes.push((field.2, text));
            } else {
                contact.push_str(&property);
            }
        }
    }
    if let Some(existing) = compact.filter(|_| !attributes.is_empty()) {
        // A compact RDF resource carries its member properties as attributes on its empty tag.
        let prefix = (0..).map(|i| format!("pcIptc{i}")).find(|p| existing.lookup_namespace_uri(Some(p)).is_none());
        if let Some(prefix) = prefix {
            let mut serialized = format!(" xmlns:{prefix}=\"{IPTC_NS}\"");
            for (local, text) in attributes {
                let escaped = xml_escape(&text).replace('\n', "&#10;").replace('\t', "&#9;").replace('\r', "&#13;");
                serialized.push_str(&format!(" {prefix}:{local}=\"{escaped}\""));
            }
            let at = existing.range().end - 2;
            edits.push((at..at, serialized));
        }
    }
    if !contact.is_empty() {
        if let Some(&existing) = owners.first() {
            insert_children(packet, existing, contact, &mut edits);
        } else {
            additions.push_str(&format!(
                "<Iptc4xmpCore:CreatorContactInfo xmlns:Iptc4xmpCore=\"{IPTC_NS}\" rdf:parseType=\"Resource\">\n{contact}</Iptc4xmpCore:CreatorContactInfo>\n"
            ));
        }
    }
    if !additions.is_empty()
        && let Some(rdf) = rdf(&doc)
    {
        let bound = rdf.lookup_namespace_uri(Some("rdf")) == Some(RDF_NS);
        insert_children(packet, rdf, split_description(&doc, &additions, bound), &mut edits);
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, replacement) in edits {
        packet.replace_range(range, &replacement);
    }
}
