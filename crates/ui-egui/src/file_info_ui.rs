//! File Info's app-owned pages. The framework owns the dialog, input and field controls; this
//! module keeps the metadata draft and applies it to the document the dialog opened on.

use std::borrow::Cow;
use std::cell::{Ref, RefCell};
use std::sync::Arc;

use craft::behavior::{DisplayOrder, ItemSource, Selection, SelectionChange};
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::contract::{
    ActivateOn, Bind, CollectionEvent, Lazy, Props as _, SaveKey, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, HeldAnswer, HeldOk, StackDialog, dialog_id};
use craft::ui::display::Divider;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::list::{List, ListRow};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::{DialogFields, FormDialog, Param, ParamKind, ParamRows, set_param_field};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use craft::ui::text::SelectableText;
use photocraft_doc::DocId;
use photocraft_engine::EngineError;
use serde_json::{Value, json};

use crate::PhotocraftApp;

mod media;
mod templates;

pub(crate) const COMMAND: &str = "file.fileInfo";
const LAST_CATEGORY: SaveKey = SaveKey::new("photocraft.fileInfo.category");
const BASIC_KEYS: [&str; 8] = ["title", "author", "authorTitle", "description", "keywords", "copyrightStatus", "copyright", "copyrightUrl"];

struct Category {
    key: &'static str,
    label: &'static str,
    tooltip: Option<&'static str>,
}

const CATEGORIES: [Category; 12] = [
    Category { key: "basic", label: "Basic", tooltip: None },
    Category { key: "cameraData", label: "Camera Data", tooltip: Some("Camera Data :: Contains the most important TIFF and Exif properties.") },
    Category { key: "origin", label: "Origin", tooltip: Some("Origin :: Displays information about the origin of the asset") },
    Category { key: "iptc", label: "IPTC", tooltip: Some("IPTC :: International Press Telecommunications Council Core schema properties") },
    Category { key: "iptcExtension", label: "IPTC Extension", tooltip: None },
    Category { key: "gpsData", label: "GPS Data", tooltip: None },
    Category { key: "audioData", label: "Audio Data", tooltip: None },
    Category { key: "videoData", label: "Video Data", tooltip: None },
    Category { key: "history", label: "History", tooltip: None },
    Category { key: "dicom", label: "DICOM", tooltip: None },
    Category { key: "assetTags", label: "Asset Tags", tooltip: None },
    Category { key: "rawData", label: "Raw Data", tooltip: Some("Raw Data :: Displays the XMP packet in raw RDF/XML form.") },
];

struct Categories;

impl DisplayOrder<String> for Categories {
    fn len(&self) -> usize {
        CATEGORIES.len()
    }

    fn key(&self, at: usize) -> String {
        CATEGORIES.get(at).map_or_else(String::new, |category| category.key.to_owned())
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        CATEGORIES.get(at).map(|category| Cow::Borrowed(category.label))
    }
}

impl ItemSource<String> for Categories {}

/// The longest Raw Data text shown as one piece, in bytes: common packets fit, so one selection
/// covers the whole text. A longer one (a big document-ancestors list) is shown in lazy pieces.
const RAW_WHOLE_BYTES: usize = 128 << 10;
/// The most lines of Raw Data text shown as one piece. One text of about 2,300 lines or more was not
/// laid out at all in a test, so the bound stays well below that.
const RAW_WHOLE_LINES: usize = 1024;
/// Raw Data lines in one lazily shown piece of the text view: only the pieces in view lay out.
const RAW_PIECE_LINES: usize = 64;
/// The most bytes of one shown line: a longer one (a malformed packet without line breaks) is
/// shown over several lines so no single layout grows with the packet.
const RAW_LINE_BYTES: usize = 2048;
/// The indent of one element level in the Raw Data text.
const RAW_INDENT: &str = "   ";
/// The deepest nesting the Raw Data text indents; a deeper packet is shown as it is, so the
/// indentation can't grow with the square of its size.
const RAW_MAX_DEPTH: usize = 64;
/// A Raw Data line's height before its piece was laid out, in points.
const RAW_LINE_ESTIMATE: f32 = 16.0;

/// The Raw Data text of a `packet`: from `<x:xmpmeta>` to `</x:xmpmeta>` without the
/// `<?xpacket?>` lines, one element per line, indented by its depth. An element holding only text
/// stays on one line, and text keeps its characters. A packet that is not well formed, or that has an
/// element holding text beside a comment, processing instruction or child element (mixed content,
/// which line breaks would change, also when the text is only whitespace beside a comment), is shown
/// as it is.
pub(crate) fn raw_data_text(packet: &str) -> String {
    indent_xml(packet).unwrap_or_else(|| packet.to_owned())
}

/// `xml` one markup item per line, indented, or `None` when its tags do not nest, it has no
/// document element or it holds a character XML does not allow.
fn indent_xml(xml: &str) -> Option<String> {
    // A character XML does not allow (`Char` in XML 1.0), such as U+0001, is not well formed anywhere.
    if !xml.chars().all(|c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)) {
        return None;
    }
    let mut out = String::with_capacity(xml.len() + xml.len() / 4);
    // The names of the open elements: an end tag must close the innermost one.
    let mut open: Vec<&str> = Vec::new();
    // For each open element, whether it holds text and whether it holds other markup: both is mixed content.
    let mut content: Vec<(bool, bool)> = Vec::new();
    // For each open element, whether whitespace was left out of it as layout and whether it holds a
    // child element: whitespace beside only comments or instructions is the element's value.
    let mut layout: Vec<(bool, bool)> = Vec::new();
    let container = |name: &str| matches!(name, "x:xmpmeta" | "rdf:RDF" | "rdf:Description" | "rdf:Bag" | "rdf:Seq" | "rdf:Alt");
    // Whether the document element was seen: a second one is not well formed.
    let mut rooted = false;
    // Marks the innermost element as holding text (`true`) or markup (`false`); `None` for mixed content.
    let holds = |content: &mut Vec<(bool, bool)>, text: bool| -> Option<()> {
        if let Some((has_text, has_markup)) = content.last_mut() {
            if text {
                *has_text = true
            } else {
                *has_markup = true
            }
            if *has_text && *has_markup {
                return None;
            }
        }
        Some(())
    };
    // The last item was a start tag, or a start tag and its text: its end tag stays on its line.
    let mut open_line = false;
    let mut rest = xml.trim_start_matches('\u{feff}');
    let newline = |out: &mut String, depth: usize| {
        if !out.is_empty() {
            out.push('\n');
        }
        for _ in 0..depth {
            out.push_str(RAW_INDENT);
        }
    };
    while !rest.is_empty() {
        let Some(text_len) = rest.find('<') else {
            if !xml_space(rest) {
                return None;
            }
            break;
        };
        if text_len > 0 {
            let (text, after) = rest.split_at(text_len);
            rest = after;
            // `]]>` may appear only as the end of a CDATA section, not in text (`<b>x]]>y</b>`).
            if !references_well_formed(text) || text.contains("]]>") {
                return None;
            }
            // Whitespace between tags is layout, but a value of only whitespace (`<a> </a>`) is kept,
            // and so is whitespace next to CDATA (`<a> <![CDATA[x]]></a>`): both are part of the value.
            // A line break in an empty RDF container (`<rdf:RDF>\n </rdf:RDF>`, the empty starting
            // packet) is layout: the end tag goes on its own line. A property keeps such a value.
            if open.last().is_some_and(|name| container(name)) && xml_space(text) && open_line && after.starts_with("</") && text.contains('\n') {
                open_line = false;
                continue;
            }
            if !xml_space(text) || (open_line && (after.starts_with("</") || after.starts_with("<![CDATA["))) {
                if open.is_empty() {
                    return None;
                }
                holds(&mut content, true)?;
                if !open_line {
                    newline(&mut out, open.len());
                }
                out.push_str(text);
            } else if let Some((spaced, _)) = layout.last_mut() {
                *spaced = true;
            }
            continue;
        }
        let close = |open: &str, end: &str| rest.strip_prefix(open).and_then(|body| body.find(end)).map(|at| open.len() + at + end.len());
        if rest.starts_with("<!--") || rest.starts_with("<?") || (rest.starts_with("<!") && !rest.starts_with("<![CDATA[")) {
            let len = if rest.starts_with("<!--") {
                close("<!--", "-->")
            } else if rest.starts_with("<?") {
                close("<?", "?>")
            } else {
                close("<!", ">")
            }?;
            let (item, after) = rest.split_at(len);
            rest = after;
            // A comment may not hold `--` or end in `-` (`<!-- a--b -->`, `<!-- a --->`).
            if item.strip_prefix("<!--").and_then(|item| item.strip_suffix("-->")).is_some_and(|body| body.contains("--") || body.ends_with('-')) {
                return None;
            }
            // A declaration (`<!DOCTYPE …>`, `<!bogus>`) is not checked, so the packet is shown as it is.
            if !item.starts_with("<!--") && !item.starts_with("<?") {
                return None;
            }
            // Only the `xpacket` instruction itself is left out, not `<?xpacket-note?>`.
            let xpacket = item.strip_prefix("<?xpacket").is_some_and(|after| after.starts_with("?>") || after.starts_with(XML_SPACE));
            if !xpacket {
                holds(&mut content, false)?;
                newline(&mut out, open.len());
                out.push_str(item);
                open_line = false;
            }
        } else if rest.starts_with("<![CDATA[") {
            let (item, after) = rest.split_at(close("<![CDATA[", "]]>")?);
            rest = after;
            if open.is_empty() {
                return None;
            }
            holds(&mut content, true)?;
            if !open_line {
                newline(&mut out, open.len());
            }
            out.push_str(item);
        } else if rest.starts_with("</") {
            let (item, after) = rest.split_at(rest.find('>')? + 1);
            rest = after;
            let name = item.trim_start_matches("</").trim_end_matches('>').trim_end_matches(XML_SPACE);
            if open.pop() != Some(name) {
                return None;
            }
            content.pop();
            // `<a> <!--note--> </a>`: its whitespace is its value, which line breaks would change.
            if layout.pop().is_some_and(|(spaced, element)| spaced && !element && !container(name)) {
                return None;
            }
            if !open_line {
                newline(&mut out, open.len());
            }
            out.push_str(item);
            open_line = false;
        } else {
            // A start tag ends at the first `>` outside a quoted attribute value.
            let mut quote = None;
            let end = rest.char_indices().skip(1).find_map(|(at, c)| match (quote, c) {
                (Some(q), _) if c == q => {
                    quote = None;
                    None
                }
                (Some(_), _) => None,
                (None, '"' | '\'') => {
                    quote = Some(c);
                    None
                }
                (None, '>') => Some(at),
                _ => None,
            })?;
            let (item, after) = rest.split_at(end + 1);
            rest = after;
            if !start_tag_well_formed(item) {
                return None;
            }
            if open.is_empty() {
                if rooted {
                    return None;
                }
                rooted = true;
            }
            holds(&mut content, false)?;
            if let Some((_, element)) = layout.last_mut() {
                *element = true;
            }
            newline(&mut out, open.len());
            out.push_str(item);
            if item.ends_with("/>") {
                open_line = false;
            } else {
                let name = item.get(1..).unwrap_or_default().split(|c: char| XML_SPACE.contains(&c) || c == '>' || c == '/').next().unwrap_or_default();
                if name.is_empty() {
                    return None;
                }
                open.push(name);
                content.push((false, false));
                layout.push((false, false));
                if open.len() > RAW_MAX_DEPTH {
                    return None;
                }
                open_line = true;
            }
        }
    }
    (rooted && open.is_empty()).then_some(out)
}

/// Whether the start tag `tag` (`<name …>` or `<name …/>`) is a name followed by
/// whitespace-separated `name = "value"` attributes in either quote, each name at most once and no
/// value holding a `<`.
fn start_tag_well_formed(tag: &str) -> bool {
    let Some(body) = tag.strip_prefix('<').and_then(|body| body.strip_suffix('>')) else { return false };
    let body = body.strip_suffix('/').unwrap_or(body);
    let is_name = |c: char| !XML_SPACE.contains(&c) && !matches!(c, '=' | '"' | '\'' | '<' | '>' | '/');
    let name_end = body.find(|c: char| !is_name(c)).unwrap_or(body.len());
    if !xml_name(&body[..name_end]) {
        return false;
    }
    let mut rest = &body[name_end..];
    let mut names = std::collections::HashSet::new();
    loop {
        let trimmed = rest.trim_start_matches(XML_SPACE);
        if trimmed.is_empty() {
            return true;
        }
        if trimmed.len() == rest.len() {
            return false;
        }
        let name_end = trimmed.find(|c: char| !is_name(c)).unwrap_or(trimmed.len());
        if !xml_name(&trimmed[..name_end]) {
            return false;
        }
        if !names.insert(&trimmed[..name_end]) {
            return false;
        }
        let Some(value) = trimmed[name_end..].trim_start_matches(XML_SPACE).strip_prefix('=').map(|value| value.trim_start_matches(XML_SPACE)) else {
            return false;
        };
        let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) else { return false };
        let Some(close) = value[1..].find(quote) else { return false };
        // A literal `<` is not allowed in an attribute value (a quoted `>` is).
        if value[1..1 + close].contains('<') || !references_well_formed(&value[1..1 + close]) {
            return false;
        }
        rest = &value[1 + close + 1..];
    }
}

/// Whether `text` is only XML whitespace (space, tab, CR, LF): layout between tags. Other
/// whitespace, such as a no-break space, is text.
fn xml_space(text: &str) -> bool {
    text.chars().all(|c| XML_SPACE.contains(&c))
}

/// XML whitespace (`S` in XML 1.0).
const XML_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Whether every `&` in `text` starts a reference a packet without a DTD can hold: one of the five
/// predefined entities (`&amp;`, `&lt;`, `&gt;`, `&apos;`, `&quot;`) or a character reference
/// (`&#65;`, `&#x41;`) to an XML character.
fn references_well_formed(text: &str) -> bool {
    text.split('&').skip(1).all(|after| {
        let Some((name, _)) = after.split_once(';') else { return false };
        let code = match name.strip_prefix("#x") {
            Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u32::from_str_radix(hex, 16).ok()).flatten(),
            None => name.strip_prefix('#').filter(|dec| dec.bytes().all(|b| b.is_ascii_digit())).and_then(|dec| dec.parse::<u32>().ok()),
        };
        match code {
            Some(code) => matches!(code, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF),
            None => matches!(name, "amp" | "lt" | "gt" | "apos" | "quot"),
        }
    })
}

/// Whether `name` is an XML name (XML 1.0 `Name`): a letter, `_` or `:` first, then also digits,
/// `-`, `.` and the other name characters.
fn xml_name(name: &str) -> bool {
    let start = |c: char| matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}');
    let mut chars = name.chars();
    chars.next().is_some_and(start)
        && chars.all(|c| start(c) || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'))
}

/// `text` as one piece up to [`RAW_WHOLE_BYTES`] and [`RAW_WHOLE_LINES`] with no line over
/// [`RAW_LINE_BYTES`], so one selection and Select All cover all of it (#21953). Another text comes
/// in pieces of [`RAW_PIECE_LINES`] lines for lazy display, each line cut into runs of at most
/// [`RAW_LINE_BYTES`] bytes.
fn raw_pieces(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    if text.is_empty() {
        return pieces;
    }
    if text.len() <= RAW_WHOLE_BYTES && text.lines().count() <= RAW_WHOLE_LINES && text.lines().all(|line| line.len() <= RAW_LINE_BYTES) {
        pieces.push(text.to_owned());
        return pieces;
    }
    let mut piece = String::new();
    let mut lines = 0;
    for line in text.split('\n') {
        let mut line = line;
        loop {
            let mut cut = line.len().min(RAW_LINE_BYTES);
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            let (run, after) = line.split_at(cut);
            if lines == RAW_PIECE_LINES {
                pieces.push(std::mem::take(&mut piece));
                lines = 0;
            }
            if lines > 0 {
                piece.push('\n');
            }
            piece.push_str(run);
            lines += 1;
            line = after;
            if line.is_empty() {
                break;
            }
        }
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// The Raw Data page's text for the Basic draft it was built from.
struct RawData {
    template: Option<Arc<str>>,
    fields: DialogFields,
    text: String,
    pieces: Vec<String>,
    error: Option<String>,
}

/// The Raw Data text for the Basic draft `fields`: the packet OK would write on the document
/// packet `xmp`, built again only after the draft changed.
fn raw_data<'a>(
    cache: &'a RefCell<Option<RawData>>,
    xmp: Option<&str>,
    opening: &DialogFields,
    fields: &DialogFields,
    template: Option<&Arc<str>>,
) -> Option<Ref<'a, RawData>> {
    if cache.borrow().as_ref().is_none_or(|raw| raw.fields != *fields || !same_packet(raw.template.as_ref(), template)) {
        let params = match template {
            Some(template) => {
                let mut params = imported_params(opening, fields);
                params["packet"] = json!(template.as_ref());
                params
            }
            None => command_params(opening, fields),
        };
        let (text, error) = match photocraft_engine::file_cmds::checked_file_info_preview(xmp, &params) {
            Ok(packet) => (raw_data_text(&packet), None),
            Err(error) => (String::new(), Some(error.to_string())),
        };
        let pieces = raw_pieces(&text);
        *cache.borrow_mut() = Some(RawData { template: template.cloned(), fields: fields.clone(), text, pieces, error });
    }
    Ref::filter_map(cache.borrow(), Option::as_ref).ok()
}

/// The Basic page schema, shared with its title/label contract tests.
pub(crate) fn basic_rows() -> Vec<Param> {
    vec![
        Param::new("title", tl!("Document Title"), ParamKind::text("")),
        Param::new("author", tl!("Author"), ParamKind::text("")),
        Param::new("authorTitle", tl!("Author Title"), ParamKind::text("")),
        Param::new("description", tl!("Description"), ParamKind::text("")).multiline(3),
        Param::new("keywords", tl!("Keywords"), ParamKind::text("")).multiline(3),
        Param::new(
            "copyrightStatus",
            tl!("Copyright Status"),
            ParamKind::choice(
                vec![
                    ("unknown".to_owned(), Label::from(tl!("Unknown"))),
                    ("copyrighted".to_owned(), Label::from(tl!("Copyrighted"))),
                    ("publicDomain".to_owned(), Label::from(tl!("Public Domain"))),
                ],
                Some("unknown".to_owned()),
            ),
        ),
        Param::new("copyright", tl!("Copyright Notice"), ParamKind::text("")).multiline(3),
        Param::new("copyrightUrl", tl!("Copyright Info URL"), ParamKind::text("")),
    ]
}

/// The reference's ten rows are always present; the four older extra rows keep their values
/// and stay below them when present. The engine alone formats camera values.
fn camera_rows(camera: &Value) -> (Vec<Param>, DialogFields) {
    let lang = crate::i18n::current();
    let mut rows = Vec::new();
    let mut fields = DialogFields::new();
    for (heading, entries) in [
        ("Camera Information", &[("make", "Make"), ("model", "Model"), ("owner", "Owner"), ("lens", "Lens")][..]),
        (
            "Shot Information",
            &[
                ("focalLength", "Focal Length"),
                ("exposure", "Exposure"),
                ("imageSize", "Image Size"),
                ("orientation", "Orientation"),
                ("resolution", "Resolution"),
                ("flash", "Flash"),
            ][..],
        ),
    ] {
        rows.push(Param::section(tl!(heading)));
        for (key, label) in entries {
            let value = camera.get(*key).and_then(Value::as_str).unwrap_or_default();
            let field = format!("camera/{key}");
            fields.set(field.clone(), value);
            rows.push(Param::read_only_text(field, crate::i18n::tr_ctx(lang, "cameraData", label), value.to_owned()));
        }
    }
    for (key, label) in [("dateTaken", "Date Taken"), ("fNumber", "F-Stop"), ("iso", "ISO Speed"), ("focalLength35mm", "Focal Length (35 mm)")] {
        if let Some(value) = camera.get(key).and_then(Value::as_str).filter(|value| !value.is_empty()) {
            let field = format!("camera/{key}");
            fields.set(field.clone(), value);
            rows.push(Param::read_only_text(field, crate::i18n::tr_ctx(lang, "cameraData", label), value.to_owned()));
        }
    }
    (rows, fields)
}

/// The GPS Data page: the camera's location, the subject's location, then the rest of the GPS tags
/// (#13834). Every row is always present; the engine alone formats the values.
fn gps_rows(gps: &Value) -> (Vec<Param>, DialogFields) {
    let lang = crate::i18n::current();
    let mut rows = Vec::new();
    let mut fields = DialogFields::new();
    for (heading, entries) in [
        (Some("Camera Location"), &[("position", "Position"), ("altitude", "Altitude"), ("imageDirection", "Image Direction")][..]),
        (Some("Subject Location"), &[("destination", "Destination"), ("bearing", "Bearing"), ("distance", "Distance")][..]),
        (
            None,
            &[
                ("timeStamp", "Time Stamp (GMT)"),
                ("receiverMovement", "Receiver Movement"),
                ("processingMethod", "Processing Method"),
                ("mapDatum", "Map Datum"),
                ("areaInformation", "Area Information"),
                ("differentialCorrection", "Differential correction"),
                ("tagVersion", "Tag version"),
            ][..],
        ),
    ] {
        if let Some(heading) = heading {
            rows.push(Param::section(tl!(heading)));
        }
        for (key, label) in entries {
            let value = gps.get(*key).and_then(Value::as_str).unwrap_or_default();
            let field = format!("gps/{key}");
            fields.set(field.clone(), value);
            rows.push(Param::read_only_text(field, crate::i18n::tr_ctx(lang, "gpsData", label), value.to_owned()));
        }
    }
    (rows, fields)
}

fn initial_fields(info: &Value) -> DialogFields {
    let mut fields = DialogFields::new();
    for key in BASIC_KEYS.into_iter().chain(media::EDITABLE) {
        let text = if key == "keywords" {
            info[key].as_array().map(|values| values.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")).unwrap_or_default()
        } else if key == "copyrightStatus" {
            info[key].as_str().unwrap_or("unknown").to_owned()
        } else if media::date_key(key) {
            media::date_display(info[key].as_str().unwrap_or_default())
        } else {
            info[key].as_str().unwrap_or_default().to_owned()
        };
        fields.set(key, text);
    }
    fields.set("loop", info["loop"].as_bool().unwrap_or_default());
    fields.snapshot();
    fields
}

fn command_params(opening: &DialogFields, fields: &DialogFields) -> Value {
    Value::Object(
        BASIC_KEYS
            .into_iter()
            .chain(media::EDITABLE)
            .filter_map(|key| {
                let text = fields.text(key).unwrap_or_default();
                if Some(text) == opening.text(key) {
                    return None;
                }
                Some((key.to_owned(), json!(text)))
            })
            .collect(),
    )
}

/// As [`command_params`], with every Basic field: a template import changed the draft's Basic values,
/// so none is left out for being the opening one.
fn imported_params(opening: &DialogFields, fields: &DialogFields) -> Value {
    let mut params = command_params(opening, fields);
    for key in BASIC_KEYS {
        params[key] = json!(fields.text(key).unwrap_or_default());
    }
    params
}

/// Opens on the last page shown, keeping Basic's values from this document, not a previous form.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let document = app.active_doc_id()?;
    let title = Label::from(crate::dialogs::file_info_title(app));
    let info = app.session.execute(COMMAND, json!({})).map_err(|error| error.to_string())?;
    let selected = saved_value::<String>(app.ctx(), &LAST_CATEGORY);
    let category = CATEGORIES.iter().find(|category| category.key == selected).map_or("basic", |category| category.key);
    let fields = initial_fields(&info);
    let templates = templates::State::new(app);
    let xmp = app.session.documents().iter().find(|state| state.doc.id == document).and_then(|state| state.doc.metadata.xmp.clone());
    let (camera_params, camera_fields) = camera_rows(&info["camera"]);
    let (gps_params, gps_fields) = gps_rows(&info["gps"]);
    let opening_pages =
        Arc::new(Pages { camera: info["camera"].clone(), gps: info["gps"].clone(), history: info["history"].as_str().unwrap_or_default().to_owned() });
    Ok(app.framework.dialogs.open(FileInfoDialog {
        document,
        templates,
        title,
        opening: fields.clone(),
        fields,
        camera: info["camera"].clone(),
        camera_params,
        camera_fields,
        gps: info["gps"].clone(),
        gps_params,
        gps_fields,
        audio_params: media::audio_rows(&info),
        video_params: media::video_rows(&info),
        history: info["history"].as_str().unwrap_or_default().to_owned(),
        opening_pages,
        media_info: info,
        xmp,
        raw: RefCell::new(None),
        category,
        reset_scroll: true,
        held: HeldAnswer::new(),
        control_refusal: None,
    }))
}

struct FileInfoDialog {
    document: DocId,
    templates: templates::State,
    title: Label,
    fields: DialogFields,
    opening: DialogFields,
    camera: Value,
    camera_params: Vec<Param>,
    camera_fields: DialogFields,
    gps: Value,
    gps_params: Vec<Param>,
    gps_fields: DialogFields,
    audio_params: Vec<Param>,
    video_params: Vec<Param>,
    media_info: Value,
    history: String,
    /// The read-only pages as the dialog opened, which the draft goes back to when it has no import.
    opening_pages: Arc<Pages>,
    /// The document's packet when the dialog opened, which OK edits.
    xmp: Option<Arc<str>>,
    /// The Raw Data text, built when shown or inspected and again after a Basic edit.
    raw: RefCell<Option<RawData>>,
    category: &'static str,
    reset_scroll: bool,
    held: HeldAnswer<Answer>,
    control_refusal: Option<EngineError>,
}

/// The read-only pages of File Info: Camera Data, GPS Data and History, as the engine reports them.
#[derive(Debug)]
struct Pages {
    camera: Value,
    gps: Value,
    history: String,
}

#[derive(Clone)]
struct Answer {
    fields: DialogFields,
    imports: templates::Imports,
    programmatic: bool,
}

impl FileInfoDialog {
    /// Camera Data, GPS Data and History show the metadata the draft leaves: what its last import
    /// merged, or the document's own while it has no import. Import, Undo and Reset all end here.
    fn show_pages(&mut self) {
        let pages = self.templates.imports.pages().unwrap_or_else(|| self.opening_pages.clone());
        (self.camera_params, self.camera_fields) = camera_rows(&pages.camera);
        (self.gps_params, self.gps_fields) = gps_rows(&pages.gps);
        self.camera = pages.camera.clone();
        self.gps = pages.gps.clone();
        self.history = pages.history.clone();
    }

    fn file_ok(&mut self, programmatic: bool) {
        if !self.held.is_waiting() && !self.held.is_accepted() {
            self.control_refusal = None;
            self.held.file(Answer { fields: self.fields.clone(), imports: self.templates.imports.clone(), programmatic });
        }
    }
}

impl StackDialog for FileInfoDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(COMMAND)
    }
    fn key(&self) -> Option<&str> {
        Some(COMMAND)
    }
    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<()> {
        if self.held.finish().is_some() {
            Some(())
        } else {
            self.file_ok(true);
            None
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let measuring = craft::ui::runtime::measure::active(ui.ctx());
        if !measuring && self.held.finish().is_some() {
            return Some(DialogResult::Ok(()));
        }
        let before = (self.fields.clone(), self.templates.packet.clone(), self.templates.imports.clone());
        let old_category = self.category;
        let mut selected = self.category;
        let mut reset_scroll = self.reset_scroll;
        let waiting = self.held.is_waiting();
        let error = self.held.refusal().map(|(error, _)| error.clone());
        let template_error = self.templates.error.clone();
        // Reset and Undo must restore opaque metadata even if the visible fields did not change.
        let mut draft = (self.fields.clone(), self.templates.packet.clone(), self.templates.imports.clone());
        let rows = basic_rows();
        let shown = FormDialog::new(self.title.clone(), Bind::bound(&mut draft))
            .opening((self.opening.clone(), None, templates::Imports::default()))
            .history(true)
            .collection_body(true)
            .accept_stays_open(true)
            .ok_enabled(!waiting)
            .footer_extra(|ui| {
                // Preferences remains a separate File Info item.
                Row::new().show(ui, |ui, _| {
                    Button::new(tl!("Preferences")).enabled(false).show(ui);
                    self.templates.show(ui, !waiting);
                });
            })
            .shaped(|dialog| {
                dialog.id(dialog_id(COMMAND)).resizable(true).overlay(|overlay| {
                    // design: allow[literal-size/vec2](File Info's resizable opening and minimum sizes in points)
                    overlay.size(egui::vec2(900.0, 640.0)).min_size(egui::vec2(560.0, 360.0))
                })
            })
            .show(ui, |ui, _, (fields, template_packet, _)| {
                Row::new().fill().enabled(!waiting).show(ui, |ui, _| {
                    let list = List::<String>::new(tl!("File Info Categories"))
                        .select(SelectMode::Single)
                        .activate(ActivateOn::Click)
                        .allow_empty(false)
                        .header(false)
                        .sizing(Sizing::Content)
                        .selection(Bind::given(Selection::single(selected.to_owned())))
                        .show_items(ui, &Categories, &mut |key, _| {
                            let category = CATEGORIES.iter().find(|category| category.key == key.as_str());
                            let row = ListRow::new(category.map_or_else(Label::default, |category| Label::from(tl!(category.label))));
                            match category.and_then(|category| category.tooltip) {
                                Some(tooltip) => row.tooltip(tl!(tooltip)),
                                None => row,
                            }
                        });
                    for event in list.events {
                        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                            && let Some(category) = keys.iter().find_map(|key| CATEGORIES.iter().find(|category| category.key == key.as_str()))
                            && category.key != selected
                        {
                            selected = category.key;
                            reset_scroll = true;
                        }
                    }
                    Divider::vertical().show(ui);
                    if selected == "rawData" {
                        // The text view takes the page's room and follows the dialog's size (#21953).
                        if let Some(raw) = raw_data(&self.raw, self.xmp.as_deref(), &self.opening, fields, template_packet.as_ref()) {
                            Stack::new().fill().scroll(Scroll::both()).label(tl!("Raw Data")).show(ui, |ui, _| {
                                if let Some(error) = &raw.error {
                                    Notice::new(Tone::Bad, error.clone()).layout(NoticeLayout::Inline).show(ui);
                                }
                                for (at, piece) in raw.pieces.iter().enumerate() {
                                    let lines = piece.lines().count().max(1) as f32;
                                    Lazy::new(("file-info-raw", at), lines * RAW_LINE_ESTIMATE).show(ui, |ui| {
                                        SelectableText::new(tl!("Raw Data"), piece).field_inset().show(ui);
                                    });
                                }
                            });
                        }
                    } else {
                        Stack::new().fill().scroll(Scroll::vertical()).label(tl!("File Info Page")).show(ui, |ui, _| {
                            // One stable scroll owner; reveal its first child on a switch instead of leaking
                            // one new scroll identity for every visit. Wheel input can interrupt the glide.
                            Lazy::new("file-info-page", 0.0).reveal(reset_scroll).show(ui, |ui| match selected {
                                "basic" => {
                                    ParamRows::new(tl!("Basic"), &rows, Bind::bound(fields)).show(ui);
                                }
                                "cameraData" => {
                                    ParamRows::new(tl!("Camera Data"), &self.camera_params, Bind::bound(&mut self.camera_fields)).read_only(true).show(ui);
                                }
                                "gpsData" => {
                                    ParamRows::new(tl!("GPS Data"), &self.gps_params, Bind::bound(&mut self.gps_fields)).read_only(true).show(ui);
                                }
                                "audioData" => {
                                    ParamRows::new(tl!("Audio Data"), &self.audio_params, Bind::bound(fields)).show(ui);
                                }
                                "videoData" => {
                                    ParamRows::new(tl!("Video Data"), &self.video_params, Bind::bound(fields)).show(ui);
                                }
                                "history" => {
                                    // design: allow[literal-size/points](File Info History's measured scrolling field height)
                                    Stack::new().fill_width().room_height(60.0).show(ui, |ui, _| {
                                        Stack::new().fill().scroll(Scroll::vertical()).label(tl!("History")).show(ui, |ui, _| {
                                            SelectableText::new(tl!("History"), &self.history).multiline().field_inset().show(ui);
                                        });
                                    });
                                }
                                _ => {}
                            });
                        });
                    }
                });
                if let Some(error) = template_error.as_ref() {
                    Notice::new(Tone::Bad, error.clone()).layout(NoticeLayout::Inline).show(ui);
                }
                if let Some(error) = &error {
                    Notice::new(Tone::Bad, error.clone()).layout(NoticeLayout::Inline).show(ui);
                }
                true
            });
        if measuring {
            return None;
        }
        (self.fields, self.templates.packet, self.templates.imports) = draft;
        // Undo and Reset move the imports with the packet: the pages follow.
        if self.templates.imports != before.2 {
            self.show_pages();
        }
        self.reset_scroll = false;
        self.category = selected;
        if selected != old_category {
            set_saved_value(ui.ctx(), &LAST_CATEGORY, selected.to_owned());
        }
        if self.fields != before.0
            || !same_packet(self.templates.packet.as_ref(), before.1.as_ref())
            || self.templates.imports != before.2
            || selected != old_category
        {
            self.held.clear_refusal();
        }
        if shown.picked == Some(0) || shown.accepted.is_some() {
            self.file_ok(false);
        }
        if shown.closed.is_some() && !self.held.is_waiting() { Some(DialogResult::Cancel) } else { None }
    }

    fn json_fields(&self) -> Option<Value> {
        let Value::Object(mut fields) = serde_json::to_value(&self.fields).ok()? else { return None };
        for (date, marker) in media::DATE_REJECTIONS {
            if fields.remove(marker).is_some() {
                fields.insert(date.into(), json!(""));
            }
        }
        fields.insert("category".into(), json!(self.category));
        fields.insert("camera".into(), self.camera.clone());
        fields.insert("gps".into(), self.gps.clone());
        fields.insert("history".into(), json!(self.history));
        let raw = raw_data(&self.raw, self.xmp.as_deref(), &self.opening, &self.fields, self.templates.packet.as_ref());
        fields.insert("rawData".into(), json!(raw.as_ref().map_or("", |raw| raw.text.as_str())));
        if let Some(error) = raw.as_ref().and_then(|raw| raw.error.as_deref()) {
            fields.insert("rawDataError".into(), json!(error));
        }
        fields.insert("document".into(), json!(self.document.0));
        for key in media::READ_ONLY {
            fields.insert(key.into(), self.media_info[key].clone());
        }
        Some(Value::Object(fields))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        if self.held.is_waiting() || self.held.is_accepted() {
            return Err(FieldRefusal::Inactive.message(field));
        }
        if field == "category" {
            let category = value
                .as_str()
                .and_then(|key| CATEGORIES.iter().find(|category| category.key == key))
                .ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            if self.category != category.key {
                self.category = category.key;
                self.reset_scroll = true;
                set_saved_value(ctx, &LAST_CATEGORY, category.key.to_owned());
            }
        } else if matches!(field, "camera" | "gps" | "document" | "history" | "rawData" | "rawDataError")
            || field.starts_with("camera/")
            || field.starts_with("gps/")
            || media::READ_ONLY.contains(&field)
        {
            return Err(FieldRefusal::ReadOnly.message(field));
        } else {
            let rows = match self.category {
                "basic" => &basic_rows(),
                "audioData" => &self.audio_params,
                "videoData" => &self.video_params,
                _ => return Err(FieldRefusal::Inactive.message(field)),
            };
            set_param_field(rows, &mut self.fields, field, value)?;
        }
        self.held.clear_refusal();
        Ok(())
    }
}

fn same_packet(a: Option<&Arc<str>>, b: Option<&Arc<str>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (None, None) => true,
        _ => false,
    }
}

/// The held OK applies through the normal command path before the host closes the dialog.
/// A refused command keeps the draft and captured document; a successful one runs only once.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    templates::take(app);
    let closed = app
        .framework
        .dialogs
        .get_by_id::<FileInfoDialog>(dialog_id(COMMAND))
        .filter(|dialog| !app.session.documents().iter().any(|state| state.doc.id == dialog.document))
        .map(StackDialog::id);
    if let Some(id) = closed {
        app.framework.dialogs.cancel_by_id(ctx, id);
    }
    // OK edits the document's packet as it is then, so the Raw Data page follows a packet changed while open.
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(dialog_id(COMMAND))
        && let Some(state) = app.session.documents().iter().find(|state| state.doc.id == dialog.document)
        && !same_packet(dialog.xmp.as_ref(), state.doc.metadata.xmp.as_ref())
    {
        dialog.xmp = state.doc.metadata.xmp.clone();
        *dialog.raw.borrow_mut() = None;
    }
    let owner = app
        .framework
        .dialogs
        .get_by_id::<FileInfoDialog>(dialog_id(COMMAND))
        .and_then(|dialog| app.framework.dialogs.open_serial(dialog.id()).map(|serial| (dialog.id(), serial, dialog.document)));
    let pending = owner.and_then(|(id, serial, document)| {
        app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(id).and_then(|dialog| {
            dialog.held.take().map(|answer| {
                let params = if answer.imports.is_empty() {
                    command_params(&dialog.opening, &answer.fields)
                } else {
                    // What was imported, not the packet it made: the step merges it into the metadata the
                    // document has when it runs. Only the Basic fields the user changed go with it, so a value
                    // the document got while the dialog was open stays, and a recording played on another
                    // document keeps that one's own title, author and the rest the import did not set. The
                    // user's changes are what differs from the imports alone on the packet the first of them
                    // was made over, never on today's: the draft still holds the values of that one. Imports
                    // that packet refuses leave the opening values to compare with.
                    let imports = answer.imports.to_json();
                    let mut untouched = dialog.opening.clone();
                    if let Some(imported) = photocraft_engine::file_cmds::imported_file_info(answer.imports.base(), &imports) {
                        let imported = initial_fields(&imported);
                        for key in BASIC_KEYS {
                            untouched.set(key, imported.text(key).unwrap_or_default().to_owned());
                        }
                    }
                    let mut params = command_params(&untouched, &answer.fields);
                    params["imports"] = imports;
                    params
                };
                (id, serial, document, answer.programmatic, params)
            })
        })
    });
    if let Some((id, serial, document, programmatic, params)) = pending {
        let result = app
            .with_document(document, |app| {
                // Programmatic OK judges this app-owned dialog while it is held. Injected input
                // already goes through the command gate in run_typed.
                if programmatic
                    && !app.automation_input
                    && let Some(authorize) = app.services.automation_command.as_ref()
                    && let Err(error) = authorize(COMMAND, &params)
                {
                    return Ok(Err(error));
                }
                Ok(app.run_typed(COMMAND, params))
            })
            .unwrap_or_else(|error| Err(EngineError::Other(error)));
        // A command may open/replace a dialog through a script event. Its answer belongs only
        // to this opening, never a replacement with the same family/id.
        if app.framework.dialogs.open_serial(id) == Some(serial)
            && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(id)
        {
            dialog.held.answer(result.as_ref().map(|_| ()).map_err(|error| Label::from(error.to_string())));
            if programmatic {
                dialog.control_refusal = result.err();
            }
        }
    }
    // The result is only a completion notification: the command already succeeded while held.
    while app.framework.dialogs.take::<FileInfoDialog>().is_some() {}
}

/// The matching control reply consumes the error behind this dialog's displayed refusal.
pub(crate) fn take_control_refusal(app: &mut PhotocraftApp, id: DialogId) -> Option<EngineError> {
    app.framework.dialogs.get_mut_by_id::<FileInfoDialog>(id)?.control_refusal.take()
}
