//! PDF/X files for a print shop (ISO 15930): PDF/X-1a and PDF/X-3 in their 2001/2002 and 2003
//! editions, and PDF/X-4.
//!
//! The flattened document is one image on one page, in the CMYK of the output condition or tagged
//! with its own ICC profile, with the trim and bleed boxes, the embedded output profile and the
//! identification the standard asks for. The other PDF writer ([`super::export_with`]) shares
//! nothing with it: PDF/X has to leave out what a plain PDF keeps (vector text with its selection
//! font, RGB vectors, page labels).

use std::io::Write as _;

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::Document;
use photocraft_geom::{Rect, TILE_SIZE};

use super::PrintImage;
use crate::{ExportResult, IoError};

/// A PDF/X standard (ISO 15930) a save can claim, that prints on a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfXStandard {
    /// PDF/X-1a:2001 (ISO 15930-1, PDF 1.3): device CMYK or gray only, in the output condition.
    X1a2001,
    /// PDF/X-1a:2003 (ISO 15930-4, PDF 1.4): as PDF/X-1a:2001; transparency stays forbidden.
    X1a2003,
    /// PDF/X-3:2002 (ISO 15930-3, PDF 1.3): device colour in the output condition, or colour
    /// tagged with an ICC version 2 profile and converted by the printer.
    X3_2002,
    /// PDF/X-3:2003 (ISO 15930-6, PDF 1.4): as PDF/X-3:2002; transparency stays forbidden.
    X3_2003,
    /// PDF/X-4 (ISO 15930-7:2010, PDF 1.6): as PDF/X-3, with ICC version 4 profiles and XMP metadata.
    X4,
}

impl PdfXStandard {
    pub const ALL: [PdfXStandard; 5] = [PdfXStandard::X1a2001, PdfXStandard::X1a2003, PdfXStandard::X3_2002, PdfXStandard::X3_2003, PdfXStandard::X4];

    /// The id scripts and recorded actions use (`"pdfStandard"`).
    pub fn id(self) -> &'static str {
        match self {
            PdfXStandard::X1a2001 => "x1a2001",
            PdfXStandard::X1a2003 => "x1a2003",
            PdfXStandard::X3_2002 => "x3-2002",
            PdfXStandard::X3_2003 => "x3-2003",
            PdfXStandard::X4 => "x4-2010",
        }
    }

    /// The standard an id names; the short forms `x1a`, `x3` and `x4` are accepted too, and
    /// `x4-2008`, which steps recorded before the 2010 edition hold (both editions identify a file alike).
    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "x1a2001" | "x1a" | "x1a-2001" => Some(PdfXStandard::X1a2001),
            "x1a2003" | "x1a-2003" => Some(PdfXStandard::X1a2003),
            "x3-2002" | "x3" | "x32002" => Some(PdfXStandard::X3_2002),
            "x3-2003" | "x32003" => Some(PdfXStandard::X3_2003),
            "x4-2010" | "x4" | "x42010" | "x4-2008" | "x42008" => Some(PdfXStandard::X4),
            _ => None,
        }
    }

    /// The name the Standard menu shows.
    pub fn name(self) -> &'static str {
        match self {
            PdfXStandard::X1a2001 => "PDF/X-1a:2001",
            PdfXStandard::X1a2003 => "PDF/X-1a:2003",
            PdfXStandard::X3_2002 => "PDF/X-3:2002",
            PdfXStandard::X3_2003 => "PDF/X-3:2003",
            PdfXStandard::X4 => "PDF/X-4:2010",
        }
    }

    /// Whether the file may embed an ICC profile of major version `major`: version 2 always,
    /// version 4 in PDF/X-4 only (PDF 1.3 and 1.4 predate it). There is no version 3.
    pub fn takes_icc_version(self, major: u8) -> bool {
        major == 2 || (major == 4 && self == PdfXStandard::X4)
    }

    /// The newest ICC major version the file may embed: PDF 1.3 and 1.4 know version 2 only.
    pub fn max_icc_version(self) -> u8 {
        match self {
            PdfXStandard::X1a2001 | PdfXStandard::X1a2003 | PdfXStandard::X3_2002 | PdfXStandard::X3_2003 => 2,
            PdfXStandard::X4 => 4,
        }
    }

    /// Whether colour may stay in the document's own ICC profile (No Conversion) rather than be
    /// converted to the output condition; PDF/X-1a allows device colour only.
    pub fn keeps_icc_colour(self) -> bool {
        !matches!(self, PdfXStandard::X1a2001 | PdfXStandard::X1a2003)
    }

    /// The PDF version a file of the standard is.
    pub fn pdf_version(self) -> &'static str {
        match self {
            PdfXStandard::X1a2001 | PdfXStandard::X3_2002 => "1.3",
            PdfXStandard::X1a2003 | PdfXStandard::X3_2003 => "1.4",
            PdfXStandard::X4 => "1.6",
        }
    }

    /// The Info dictionary's `GTS_PDFXVersion` (and the XMP `pdfxid:GTS_PDFXVersion`).
    fn version_key(self) -> &'static str {
        match self {
            // The 2001 edition names PDF/X-1a in `GTS_PDFXConformance`. The 2003 one names it here and has no such key
            // (CGATS Application Notes for PDF/X Standards, version 4, 2.3; CGATS registry of GTS_ names).
            PdfXStandard::X1a2001 => "PDF/X-1:2001",
            PdfXStandard::X1a2003 => "PDF/X-1a:2003",
            PdfXStandard::X3_2002 => "PDF/X-3:2002",
            PdfXStandard::X3_2003 => "PDF/X-3:2003",
            PdfXStandard::X4 => "PDF/X-4",
        }
    }
}

/// What a PDF/X file adds to the page: the output intent, the trim and bleed boxes and the
/// identification its standard requires.
struct XPage<'a> {
    standard: PdfXStandard,
    /// The output profile (CMYK), embedded as the intent's `DestOutputProfile`.
    profile: &'a [u8],
    /// The intent's `OutputCondition`: the save's text, or the profile's description.
    condition: &'a str,
    /// The intent's `OutputConditionIdentifier`: the save's, or [`CUSTOM_CONDITION`].
    identifier: &'a str,
    /// The intent's `RegistryName`, where `identifier` is registered.
    registry: Option<&'a str>,
    title: &'a str,
    /// The trim box (pt, origin bottom-left); the media box is the bleed box.
    trim: (f64, f64, f64, f64),
    /// When the file was written (UTC): the Info and XMP dates.
    created: chrono::DateTime<chrono::Utc>,
    /// 32 hex digits for the trailer's `/ID` (and the XMP document id).
    id: String,
}

fn pdf_string(s: &str) -> String {
    let mut o = String::from("(");
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            c if c.is_ascii() && !c.is_ascii_control() => o.push(c),
            _ => o.push('?'),
        }
    }
    o.push(')');
    o
}

fn deflate(data: &[u8]) -> Vec<u8> {
    // Level 3: zlib-rs level 1 writes static Huffman blocks only (13-30% bigger on photos).
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(3));
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// A PDF text string: literal for printable ASCII, else UTF-16BE with a byte order mark, so a
/// title in any script survives (and matches the XMP title PDF/X-4 checks it against).
fn pdf_text(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) {
        return pdf_string(s);
    }
    let mut o = String::from("<FEFF");
    for u in s.encode_utf16() {
        o.push_str(&format!("{u:04X}"));
    }
    o.push('>');
    o
}

/// `c`, or a space for a character XML has no place for: a control character or a noncharacter.
fn xml_char(c: char) -> char {
    if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') { ' ' } else { c }
}

fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(xml_char(c)),
        }
    }
    o
}

/// The XMP packet a PDF/X-4 file carries (ISO 15930-7): the same title, dates, producer and
/// trapping as the Info dictionary, the document ids and the PDF/X version.
fn xmp_packet(x: &XPage, producer: &str) -> String {
    let date = x.created.format("%Y-%m-%dT%H:%M:%S+00:00").to_string();
    let part = |a: usize, b: usize| x.id.get(a..b).unwrap_or("0");
    let doc_id = format!("uuid:{}-{}-{}-{}-{}", part(0, 8), part(8, 12), part(12, 16), part(16, 20), part(20, 32));
    let title = xml_escape(x.title);
    let producer = xml_escape(producer);
    let version = x.standard.version_key();
    [
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>",
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">",
        " <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">",
        "  <rdf:Description rdf:about=\"\"",
        "    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"",
        "    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"",
        "    xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"",
        "    xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\"",
        "    xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\">",
        "   <dc:format>application/pdf</dc:format>",
        &format!("   <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>"),
        &format!("   <xmp:CreateDate>{date}</xmp:CreateDate>"),
        &format!("   <xmp:ModifyDate>{date}</xmp:ModifyDate>"),
        &format!("   <xmp:MetadataDate>{date}</xmp:MetadataDate>"),
        "   <xmp:CreatorTool>PhotoCraft</xmp:CreatorTool>",
        &format!("   <pdf:Producer>{producer}</pdf:Producer>"),
        "   <pdf:Trapped>False</pdf:Trapped>",
        &format!("   <xmpMM:DocumentID>{doc_id}</xmpMM:DocumentID>"),
        &format!("   <xmpMM:InstanceID>{doc_id}</xmpMM:InstanceID>"),
        "   <xmpMM:VersionID>1</xmpMM:VersionID>",
        "   <xmpMM:RenditionClass>default</xmpMM:RenditionClass>",
        &format!("   <pdfxid:GTS_PDFXVersion>{version}</pdfxid:GTS_PDFXVersion>"),
        "  </rdf:Description>",
        " </rdf:RDF>",
        "</x:xmpmeta>",
        "<?xpacket end=\"w\"?>",
    ]
    .join("\n")
}

/// A stream object's body: `dict` (without the brackets) plus its length, then `data`.
fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(b"\nendstream");
    body
}

/// A PDF/X file of one page: the image alone, with no text (an unembedded font isn't allowed).
fn write_pdf_x(img: &PrintImage, (pw, ph): (f64, f64), x: &XPage) -> Vec<u8> {
    let version = x.standard.pdf_version();
    let mut out: Vec<u8> = format!("%PDF-{version}\n").into_bytes();
    out.extend_from_slice(b"%\xe2\xe3\xcf\xd3\n");
    let mut offsets: Vec<usize> = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    let icc = img.icc.as_deref();
    // 1 catalog, 2 pages, 3 page, 4 contents, 5 image, 6 the output profile, 7 the Info
    // dictionary, then the image's ICC profile (optional) and the XMP metadata (PDF/X-4).
    let icc_obj = 8;
    let xmp_obj = if icc.is_some() { 9 } else { 8 };
    let producer = format!("PhotoCraft {}", env!("CARGO_PKG_VERSION"));
    let metadata = if x.standard == PdfXStandard::X4 { format!(" /Metadata {xmp_obj} 0 R") } else { String::new() };
    let registry = x.registry.map(|name| format!(" /RegistryName {}", pdf_text(name))).unwrap_or_default();
    obj(
                &mut out,
                format!(
                    "<< /Type /Catalog /Pages 2 0 R{metadata} /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier {} /OutputCondition {}{registry} /Info {} /DestOutputProfile 6 0 R >>] >>",
                    pdf_text(x.identifier),
                    pdf_text(x.condition),
                    pdf_text(x.condition)
                )
                .as_bytes(),
            );
    obj(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    let (tx0, ty0, tx1, ty1) = x.trim;
    obj(
                &mut out,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /BleedBox [0 0 {pw:.2} {ph:.2}] /TrimBox [{} {} {} {}] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>",
                    box_number(tx0),
                    box_number(ty0),
                    box_number(tx1),
                    box_number(ty1)
                )
                .as_bytes(),
            );
    // An explicit white page, so every viewer (and rasteriser) shows paper, not transparency.
    let content = format!("q 1 g 0 0 {pw:.2} {ph:.2} re f Q\nq {pw:.3} 0 0 {ph:.3} 0 0 cm /Im0 Do Q\n");
    obj(&mut out, &stream("/Filter /FlateDecode", &deflate(content.as_bytes())));
    let device = match img.channels {
        1 => "/DeviceGray",
        4 => "/DeviceCMYK",
        _ => "/DeviceRGB",
    };
    let cs = if icc.is_some() { format!("[/ICCBased {icc_obj} 0 R]") } else { device.to_string() };
    obj(
        &mut out,
        &stream(
            &format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {cs} /BitsPerComponent 8 /Filter /FlateDecode", img.width, img.height),
            &deflate(&img.data),
        ),
    );
    obj(&mut out, &stream("/N 4 /Filter /FlateDecode", &deflate(x.profile)));
    let date = pdf_string(&x.created.format("D:%Y%m%d%H%M%S+00'00'").to_string());
    let conformance = if x.standard == PdfXStandard::X1a2001 { " /GTS_PDFXConformance (PDF/X-1a:2001)" } else { "" };
    obj(
        &mut out,
        format!(
            "<< /Title {} /Creator (PhotoCraft) /Producer {} /CreationDate {date} /ModDate {date} /Trapped /False /GTS_PDFXVersion {}{conformance} >>",
            pdf_text(x.title),
            pdf_string(&producer),
            pdf_string(x.standard.version_key()),
        )
        .as_bytes(),
    );
    if let Some(icc) = icc {
        obj(&mut out, &stream(&format!("/N {} /Alternate {device} /Filter /FlateDecode", img.channels), &deflate(icc)));
    }
    if x.standard == PdfXStandard::X4 {
        // Unfiltered, so preflight tools and asset managers read it without decoding.
        obj(&mut out, &stream("/Type /Metadata /Subtype /XML", xmp_packet(x, &producer).as_bytes()));
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    let extra = format!(" /Info 7 0 R /ID [<{}> <{}>]", x.id, x.id);
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R{extra} >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

/// The channels a PDF page of `doc` has per pixel: 1 (gray), 3 (RGB) or 4 (CMYK).
fn page_channels(doc: &Document) -> std::result::Result<usize, IoError> {
    if doc.size.width == 0 || doc.size.height == 0 {
        return Err(IoError::Unsupported("PDF needs a document with non-zero width and height; nothing was written".into()));
    }
    match doc.mode {
        ColorMode::Rgb => Ok(3),
        ColorMode::Grayscale => Ok(1),
        ColorMode::Cmyk => Ok(4),
        m => Err(IoError::Unsupported(format!("PDF/X saves RGB, Grayscale and CMYK documents; {m:?} needs converting to RGB first (Image > Mode)"))),
    }
}

/// The document flattened over paper, handed to `band` one band of tile rows at a time, top to
/// bottom: `device` values per pixel in `0..=1` (CMYK: 1 = full ink), so a large page needs no
/// full-size float copy beside its composite.
fn page_bands(
    doc: &Document,
    device: usize,
    ctl: &photocraft_raster::Interrupt,
    mut band: impl FnMut(&[f32]) -> std::result::Result<(), IoError>,
) -> std::result::Result<(), IoError> {
    let fmt = doc.pixel_format();
    let n = fmt.channels().max(1);
    let canvas = doc.bounds();
    let surface = photocraft_compose::flatten_to_surface(doc, PixelFormat::new(fmt.mode, fmt.sample, true), None);
    // Straight alpha, composited here over paper: white in RGB/Gray (1 = full light), zero ink
    // in CMYK (0 = paper).
    let paper = if doc.mode == ColorMode::Cmyk { 0.0 } else { 1.0 };
    let (mut values, mut samples) = (Vec::new(), Vec::new());
    let mut y = canvas.y0;
    while y < canvas.y1 {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        let rows = Rect::new(canvas.x0, y, canvas.x1, y.saturating_add(TILE_SIZE).min(canvas.y1));
        surface.read_region_into(rows, &mut values);
        samples.clear();
        for px in values.chunks(n) {
            let a = px.last().copied().unwrap_or(1.0).clamp(0.0, 1.0);
            samples.extend(px.iter().take(device).map(|v| v * a + paper * (1.0 - a)));
        }
        band(&samples)?;
        y = rows.y1;
    }
    Ok(())
}

fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Whether `profile` can be a PDF/X output condition: a printer's CMYK profile with its tables both
/// ways. A header alone isn't enough: numbers saved unchanged would have no meaning.
pub fn describes_printer(profile: &craft_cms::Profile) -> bool {
    profile.color_space == craft_cms::ColorSpace::Cmyk
        && profile.class == craft_cms::ProfileClass::Output
        && profile.device_to_pcs(craft_cms::Intent::RelativeColorimetric).is_ok()
        && profile.can_be_destination()
}

/// Whether `profile` can describe a document's colour. ICCBased takes input, display, output and
/// colour space profiles; a device link or an abstract profile has no colour space of its own.
pub fn describes_colour(profile: &craft_cms::Profile) -> bool {
    use craft_cms::ProfileClass as C;
    matches!(profile.class, C::Input | C::Display | C::Output | C::ColorSpace) && profile.device_to_pcs(craft_cms::Intent::RelativeColorimetric).is_ok()
}

/// The page size in points: pixels ÷ resolution × 72.
pub fn page_size(doc: &Document) -> (f64, f64) {
    let dpi = f64::from(doc.resolution_dpi.max(1.0));
    (f64::from(doc.size.width) * 72.0 / dpi, f64::from(doc.size.height) * 72.0 / dpi)
}

/// `mm` in points.
pub fn millimetres_to_points(mm: f64) -> f64 {
    mm * 72.0 / 25.4
}

/// The trim box (x0, y0, x1, y1 in points, origin bottom-left) `bleed_pt` inside a page of
/// `page_pt`, rounded as the file writes it; `None` when that leaves no trim. A box that is
/// positive only before rounding would be written empty.
pub fn trim_box((pw, ph): (f64, f64), bleed_pt: f64) -> Option<(f64, f64, f64, f64)> {
    let b = bleed_pt.max(0.0);
    let written = |v: f64| box_number(v).parse::<f64>().ok().filter(|v| v.is_finite());
    let (x0, y0, x1, y1) = (written(b)?, written(b)?, written(pw - b)?, written(ph - b)?);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// A page box coordinate as the file writes it: to 0.01 pt.
fn box_number(v: f64) -> String {
    format!("{v:.2}")
}

const FLATTENED: &str = "PDF was saved flattened: layers, masks-as-editable and transparency are not preserved";

/// The PDF Options a save asks for (File › Save As › PDF): a plain PDF, or a PDF/X file for
/// print.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfOptions {
    /// `Some` writes a PDF/X file (ISO 15930).
    pub x: Option<PdfX>,
}

/// The `OutputConditionIdentifier` of a condition no registry lists: the embedded profile defines it.
pub const CUSTOM_CONDITION: &str = "Custom";

/// How a PDF/X output intent names its printing condition besides embedding the profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PdfXCondition {
    /// The condition in words (`OutputCondition`); `None`: the profile's description.
    pub text: Option<String>,
    /// Its reference name (`OutputConditionIdentifier`); `None`: [`CUSTOM_CONDITION`]. A registered
    /// name (FOGRA39, …) is never guessed: a wrong one would claim another press condition.
    pub identifier: Option<String>,
    /// The registry that lists [`Self::identifier`] (`RegistryName`); written only beside one, as
    /// `Custom` is no registry's entry.
    pub registry: Option<String>,
}

impl PdfXCondition {
    /// The condition named by nothing but its profile.
    pub const UNNAMED: PdfXCondition = PdfXCondition { text: None, identifier: None, registry: None };

    /// Whether a registry can list [`Self::identifier`]: one is given, and it isn't [`CUSTOM_CONDITION`].
    pub fn can_be_registered(&self) -> bool {
        self.identifier.as_deref().is_some_and(|identifier| !identifier.eq_ignore_ascii_case(CUSTOM_CONDITION))
    }
}

/// A PDF/X file for one output condition, described by an embedded CMYK output profile, with the
/// trim and bleed boxes a printer imposes by. With [`Self::convert`] (always for PDF/X-1a), colour
/// that isn't already in that condition is converted to it; otherwise (PDF/X-3 and PDF/X-4 only) it stays in the document's profile,
/// embedded with the image, and the printer converts it. A CMYK or gray document already in the
/// condition keeps its numbers either way.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfX {
    pub standard: PdfXStandard,
    /// What the output intent calls the condition.
    pub condition: PdfXCondition,
    /// The CMYK output profile: ICC version 2 for PDF/X-1a and PDF/X-3 (PDF 1.3 and 1.4 predate v4),
    /// version 2 or 4 for PDF/X-4.
    pub profile: std::sync::Arc<Vec<u8>>,
    /// The profile the document's colour is in. `None` keeps a CMYK or gray document's numbers as
    /// the output condition's; an RGB document is then read as sRGB.
    pub source: Option<std::sync::Arc<Vec<u8>>>,
    /// Convert colour to [`Self::profile`] (Convert to Destination) rather than tag it with
    /// [`Self::source`] (No Conversion). PDF/X-1a always converts.
    pub convert: bool,
    pub intent: craft_cms::Intent,
    pub bpc: bool,
    /// The bleed already inside the document, in points: the trim box sits this far inside the
    /// page on every side.
    pub bleed_pt: f64,
}

/// 32 hex digits from the page `data`, the Info values in `info` (title, standard, output
/// condition) and `salt` (the save time), two FNV-1a passes, for the trailer's file `/ID` and the
/// XMP document id: ISO 32000 asks for the Info values in it, so two saves of the same pixels in
/// one second under other names get different ids.
fn file_id(data: &[u8], info: &[&str], salt: u64) -> String {
    let bytes = info.iter().flat_map(|s| s.as_bytes().iter().chain([&0u8])).chain(data.iter());
    let fnv = |seed: u64| bytes.clone().fold(seed ^ salt, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    format!("{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}

/// `doc` as the PDF/X file `x` describes, dated now.
pub(crate) fn export(doc: &Document, x: &PdfX, ctl: &photocraft_raster::Interrupt) -> std::result::Result<ExportResult, IoError> {
    // `web_time` reads the browser's clock on wasm, where `std`'s has none.
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    export_x(doc, x, secs, ctl)
}

fn export_x(doc: &Document, x: &PdfX, secs: u64, ctl: &photocraft_raster::Interrupt) -> std::result::Result<ExportResult, IoError> {
    ctl.check().map_err(|_| IoError::Cancelled)?;
    use craft_cms::{Builtin, ColorSpace, Profile, Transform};
    let name = x.standard.name();
    let bad = |m: String| IoError::Unsupported(format!("{name}: {m}"));
    let dst = Profile::parse(&x.profile).map_err(|e| bad(format!("the output profile can't be read ({e})")))?;
    if dst.color_space != ColorSpace::Cmyk {
        return Err(bad(format!("the output condition needs a CMYK profile; \"{}\" is {:?}", dst.description, dst.color_space)));
    }
    if dst.class != craft_cms::ProfileClass::Output {
        return Err(bad(format!(
            "the output condition needs a printer (output) profile and \"{}\" is a {:?} profile; choose the printer's profile",
            dst.description, dst.class
        )));
    }
    if !describes_printer(&dst) {
        return Err(bad(format!("the output profile \"{}\" has no color tables; choose the printer's profile", dst.description)));
    }
    let max = x.standard.max_icc_version();
    if !x.standard.takes_icc_version(dst.version.0) {
        return Err(bad(format!(
            "the output profile must be ICC version {} and \"{}\" is version {}; choose the printer's profile (for example Coated FOGRA39 or ISO Coated v2){}",
            if max == 2 { "2" } else { "2 or 4" },
            dst.description,
            dst.version.0,
            if max == 2 { ", or save PDF/X-4, which takes version 4 profiles" } else { "" }
        )));
    }
    let (pw, ph) = page_size(doc);
    let b = x.bleed_pt.max(0.0);
    let trim = trim_box((pw, ph), b).ok_or_else(|| bad(format!("a {b:.2} pt bleed leaves no trim on a {pw:.2} × {ph:.2} pt page")))?;
    let device = page_channels(doc)?;
    let mut warnings = vec![FLATTENED.to_string()];
    // A plain PDF gets a page per artboard; this writer has one page, the whole canvas.
    if !doc.artboards().is_empty() {
        warnings.push(format!("{name}: the document's artboards were saved together on one page"));
    }
    // The page is one CMYK, gray or ICC-tagged image: it has no plate for a spot ink.
    let spots: Vec<&str> = doc.channels.iter().filter(|ch| ch.spot.is_some()).map(|ch| ch.name.as_str()).collect();
    if !spots.is_empty() {
        warnings.push(format!("{name}: spot channels were not written ({}); a plain PDF keeps them as spot plates", spots.join(", ")));
    }
    let space = |m: ColorMode| match m {
        ColorMode::Grayscale => ColorSpace::Gray,
        ColorMode::Cmyk => ColorSpace::Cmyk,
        _ => ColorSpace::Rgb,
    };
    let source = || -> std::result::Result<(Profile, std::sync::Arc<Vec<u8>>), IoError> {
        let (src, bytes) = match &x.source {
            Some(bytes) => (Profile::parse(bytes).map_err(|e| bad(format!("the document's profile can't be read ({e})")))?, bytes.clone()),
            None => {
                let p = if doc.mode == ColorMode::Grayscale { Builtin::SGray.profile().clone() } else { Builtin::Srgb.profile().clone() };
                let bytes = p.to_bytes();
                (p, bytes)
            }
        };
        if !describes_colour(&src) {
            return Err(bad(format!(
                "the document's profile \"{}\" ({:?}) can't describe its colour; assign an RGB, gray or CMYK profile",
                src.description, src.class
            )));
        }
        if src.color_space != space(doc.mode) {
            return Err(bad(format!("\"{}\" is a {:?} profile, not the document's {:?}", src.description, src.color_space, doc.mode)));
        }
        Ok((src, bytes))
    };
    let keeps_numbers = matches!((doc.mode, &x.source), (ColorMode::Cmyk | ColorMode::Grayscale, None));
    let failed = |e: craft_cms::CmsError| bad(format!("can't convert to \"{}\" ({e})", dst.description));
    let (transform, icc) = if keeps_numbers {
        (None, None)
    } else if x.convert || !x.standard.keeps_icc_colour() {
        let (src, _) = source()?;
        let t = Transform::new(&src, &dst, x.intent, x.bpc).map_err(failed)?;
        warnings.push(format!("{name}: colour converted from \"{}\" to \"{}\"", src.description, dst.description));
        (Some(t), None)
    } else {
        let (src, bytes) = source()?;
        if !x.standard.takes_icc_version(src.version.0) {
            return Err(bad(format!(
                "the document's profile \"{}\" is ICC version {}, which this standard can't embed (PDF/X-1a and PDF/X-3 take version 2, PDF/X-4 versions 2 and 4); convert the colour to the output profile{}",
                src.description,
                src.version.0,
                if x.standard == PdfXStandard::X4 { "" } else { ", or save PDF/X-4" }
            )));
        }
        (None, Some(bytes.to_vec()))
    };
    if !doc.metadata.text.is_empty() {
        warnings.push("free-form text metadata is not supported by PDF; it will be dropped".into());
    }
    let channels = if transform.is_some() { 4 } else { device };
    // Paper stays paper: the transform lands white a fraction of a percent off zero ink, which
    // would print a tint over every blank area. Not for absolute colorimetric, whose point is to
    // simulate the source's paper white (the CMS leaves its white alone too).
    let clean_paper = doc.mode != ColorMode::Cmyk && x.intent != craft_cms::Intent::AbsoluteColorimetric;
    let mut data: Vec<u8> = Vec::new();
    let mut inks: Vec<f32> = Vec::new();
    page_bands(doc, device, ctl, |samples| {
        let Some(t) = &transform else {
            data.extend(samples.iter().copied().map(to8));
            return Ok(());
        };
        inks.clear();
        inks.resize(samples.len() / device * 4, 0.0);
        t.convert_f32(samples, device, &mut inks, 4, false).map_err(failed)?;
        if clean_paper {
            for (src, ink) in samples.chunks_exact(device).zip(inks.as_chunks_mut::<4>().0) {
                if src.iter().all(|&v| v >= 1.0) {
                    ink.fill(0.0);
                }
            }
        }
        data.extend(inks.iter().copied().map(to8));
        Ok(())
    })?;
    // Characters XML can't hold become spaces, in the Info title and the XMP alike, so the two agree.
    let title: String = doc.name.rsplit_once('.').map_or(doc.name.as_str(), |(stem, _)| stem).chars().map(xml_char).collect();
    let title = match title.trim() {
        "" => "Untitled",
        t => t,
    };
    let bleed = format!("{b:.4}");
    let profile_hash = file_id(&x.profile, &[], 0);
    let condition = x.condition.text.as_deref().unwrap_or(&dst.description);
    let identifier = x.condition.identifier.as_deref().unwrap_or(CUSTOM_CONDITION);
    let registry = x.condition.registry.as_deref().filter(|_| x.condition.can_be_registered());
    let id = file_id(&data, &[title, x.standard.id(), condition, identifier, registry.unwrap_or(""), &bleed, &profile_hash], secs);
    let image = PrintImage { width: doc.size.width, height: doc.size.height, channels, data, icc };
    let created = i64::try_from(secs).ok().and_then(|s| chrono::DateTime::from_timestamp(s, 0)).unwrap_or_default();
    let xp = XPage { standard: x.standard, profile: &x.profile, condition, identifier, registry, title, trim, created, id };
    Ok(ExportResult { bytes: write_pdf_x(&image, (pw, ph), &xp), warnings })
}

#[cfg(test)]
mod tests;
