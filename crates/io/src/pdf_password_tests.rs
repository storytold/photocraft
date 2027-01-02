//! #31009: a saved PDF protected with a password to open it and a permissions password that
//! limits printing, changes and copying. Files are read back with craft-pdf's object layer and
//! with lopdf, a reader that shares no code with the writer.

use std::sync::Arc;

use craft_pdf::cos::{CosError, Document as CosDocument, Object};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, Note, Size};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::pdf::security::{PdfChanges, PdfEncryption, PdfLimits, PdfPassword, PdfPrinting, PdfSecurity, SecurityProblem, protect_with_entropy};
use crate::{ExportOptions, IoError};

const ENTROPY: [u8; 48] = [7; 48];

/// A small grey RGB document, with `notes`.
fn doc(notes: Vec<Note>) -> Document {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut d = Document::new("protected.pdf", Size { width: 40, height: 30 }, ColorMode::Rgb, SampleType::U8);
    let mut s = Surface::new(fmt);
    let px: Vec<f32> = [0.5, 0.5, 0.5, 1.0].iter().copied().cycle().take(40 * 30 * 4).collect();
    s.write_region(Rect::from_xywh(0, 0, 40, 30), &px);
    d.layers = vec![Layer::new("Paper", LayerContent::Raster(s))].into();
    d.resolution_dpi = 72.0;
    d.notes = notes;
    d
}

fn plain_pdf() -> Vec<u8> {
    crate::export(&doc(Vec::new()), "protected.pdf", &ExportOptions::default()).expect("plain PDF").bytes
}

fn pw(s: &str) -> PdfPassword {
    PdfPassword::new(s)
}

fn open_only(open: &str, encryption: PdfEncryption) -> PdfSecurity {
    PdfSecurity { open: Some(pw(open)), permissions: None, encryption }
}

fn limits_only(owner: &str, limits: PdfLimits, encryption: PdfEncryption) -> PdfSecurity {
    PdfSecurity { open: None, permissions: Some((pw(owner), limits)), encryption }
}

fn protect(security: &PdfSecurity) -> Vec<u8> {
    protect_with_entropy(plain_pdf(), security, &ENTROPY).expect("encrypted")
}

fn open(bytes: &[u8], password: Option<&str>) -> Result<CosDocument, CosError> {
    CosDocument::open_with_password(Arc::new(bytes.to_vec()), password)
}

/// `/V`, `/R`, `/Length` and `/P` of the file's `/Encrypt`.
fn encrypt_values(bytes: &[u8], password: Option<&str>) -> (i64, i64, i64, i32) {
    let d = open(bytes, password).expect("opens");
    let h = d.security().expect("encrypted").dict();
    (h.v, h.r, h.length_bits, h.p)
}

/// The catalog's `/Version`, if it has one.
fn catalog_version(d: &CosDocument) -> Option<Vec<u8>> {
    let root = d.trailer().get(b"Root").cloned()?;
    let catalog = d.resolve(&root);
    match catalog.as_ref() {
        Object::Dict(c) => match c.get(b"Version") {
            Some(Object::Name(n)) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The pages lopdf finds in a file that opens without a password. lopdf decrypts such a file
/// while loading it (and 0.38 can't load one that needs a password).
fn lopdf_pages(bytes: &[u8]) -> Result<usize, String> {
    let d = lopdf::Document::load_mem(bytes).map_err(|e| e.to_string())?;
    Ok(d.get_pages().len())
}

/// The first page rendered at 72 dpi by hayro, a reader with its own parser and decryption (the
/// object layer that encrypted the file plays no part), with `password`.
fn hayro_render(bytes: &[u8], password: Option<&str>) -> Result<Vec<u8>, String> {
    let pdf = craft_pdf::open_slice_with_options(bytes, password, &craft_pdf::OpenOptions::default()).map_err(|e| e.to_string())?;
    let page = pdf.pages().first().ok_or("no page")?;
    let options = craft_pdf::raster::Options {
        scale: [1.0, 1.0],
        size: None,
        offset: [0.0, 0.0],
        background: [255, 0, 0, 255],
        color_replacement: None,
        max_coverage: None,
        hard_edges: false,
    };
    let cache = craft_pdf::raster::RenderCache::new();
    let raster = craft_pdf::raster::render(page, &cache, &craft_pdf::interpret::InterpreterSettings::default(), &options).map_err(|e| format!("{e:?}"))?;
    Ok(raster.bytes().to_vec())
}

/// The plain file's page as hayro renders it: the grey image over the whole page.
fn plain_render() -> Vec<u8> {
    let page = hayro_render(&plain_pdf(), None).expect("the plain file renders");
    assert_eq!(page.len(), 40 * 30 * 4);
    assert!(page.chunks(4).all(|px| px == [128, 128, 128, 255]), "the page is the grey image");
    page
}

#[test]
fn an_open_password_is_needed_to_open_the_file() {
    for encryption in PdfEncryption::ALL {
        let bytes = protect(&open_only("s3cret", encryption));
        assert!(matches!(open(&bytes, None), Err(CosError::NeedsPassword)), "{encryption:?} opened without a password");
        assert!(matches!(open(&bytes, Some("wrong")), Err(CosError::WrongPassword)), "{encryption:?} opened with a wrong password");
        let d = open(&bytes, Some("s3cret")).expect("opens with the password");
        assert!(!d.permissions().expect("encrypted").owner, "the open password is not an owner password");
        // Another reader shows the same page as the plain file with the password, and nothing
        // without it.
        assert!(hayro_render(&bytes, Some("s3cret")) == Ok(plain_render()), "{encryption:?}");
        assert!(hayro_render(&bytes, None).is_err(), "{encryption:?}: hayro opened it without the password");
        assert!(hayro_render(&bytes, Some("wrong")).is_err(), "{encryption:?}: hayro opened it with a wrong password");
    }
}

#[test]
fn an_open_password_alone_allows_everything_after_opening() {
    let bytes = protect(&open_only("s3cret", PdfEncryption::Aes256));
    let p = open(&bytes, Some("s3cret")).expect("opens").permissions().expect("encrypted");
    assert!(p.print() && p.modify() && p.copy() && p.annotate(), "{p:?}");
}

#[test]
fn a_permissions_password_alone_opens_freely_and_keeps_the_limits() {
    let cases: [(PdfLimits, i32); 8] = [
        (PdfLimits::default(), 0),
        (PdfLimits { printing: PdfPrinting::LowResolution, ..Default::default() }, 1 << 2),
        (PdfLimits { printing: PdfPrinting::HighResolution, ..Default::default() }, (1 << 2) | (1 << 11)),
        (PdfLimits { changes: PdfChanges::Pages, ..Default::default() }, 1 << 10),
        (PdfLimits { changes: PdfChanges::FormFields, ..Default::default() }, 1 << 8),
        (PdfLimits { changes: PdfChanges::Comments, ..Default::default() }, (1 << 5) | (1 << 8)),
        (PdfLimits { changes: PdfChanges::AnyExceptExtracting, ..Default::default() }, (1 << 3) | (1 << 5) | (1 << 8) | (1 << 10)),
        (PdfLimits { copy: true, screen_readers: true, ..Default::default() }, (1 << 4) | (1 << 9)),
    ];
    // Bits 7-8 and 13-32 are reserved and written as 1 (ISO 32000-1 Table 22); bits 1-2 are 0.
    let reserved = !0xFFF | 0xC0;
    for encryption in PdfEncryption::ALL {
        for (limits, bits) in cases {
            let bytes = protect(&limits_only("owner-pw", limits, encryption));
            let d = open(&bytes, None).unwrap_or_else(|e| panic!("{encryption:?} {limits:?} needs a password: {e}"));
            let p = d.permissions().expect("encrypted");
            assert!(!p.owner);
            assert_eq!(p.bits, bits | reserved, "{encryption:?} {limits:?}");
            assert_eq!(p.print(), limits.printing != PdfPrinting::None, "{limits:?}");
            assert_eq!(p.copy(), limits.copy, "{limits:?}");
            assert_eq!(lopdf_pages(&bytes), Ok(1), "{encryption:?}: lopdf opens it freely");
            assert!(hayro_render(&bytes, None) == Ok(plain_render()), "{encryption:?}: hayro shows the page");
            // The permissions password is the owner password.
            assert!(open(&bytes, Some("owner-pw")).expect("opens").permissions().expect("encrypted").owner);
        }
    }
    // Screen readers alone.
    let only_readers = PdfLimits { screen_readers: true, ..Default::default() };
    assert_eq!(only_readers.permission_bits(), 1 << 9);
}

/// The measured file: both passwords at PDF 1.4, nothing allowed.
#[test]
fn both_passwords_rc4_nothing_allowed_gives_v2_r3_128_p_minus_3904() {
    let security = PdfSecurity { open: Some(pw("open")), permissions: Some((pw("limits"), PdfLimits::default())), encryption: PdfEncryption::Rc4_128 };
    let bytes = protect(&security);
    assert!(matches!(open(&bytes, None), Err(CosError::NeedsPassword)));
    assert_eq!(encrypt_values(&bytes, Some("open")), (2, 3, 128, -3904));
    assert!(!open(&bytes, Some("open")).expect("user").permissions().expect("encrypted").owner);
    assert!(open(&bytes, Some("limits")).expect("owner").permissions().expect("encrypted").owner);
    let plain = Ok(plain_render());
    assert!(hayro_render(&bytes, Some("open")) == plain, "hayro shows the page with the open password");
    // (hayro opens 128-bit RC4 with the open password only; the object layer above checks the
    // permissions password.)
    let d = open(&bytes, Some("open")).expect("opens");
    assert_eq!(catalog_version(&d), None);
    assert_eq!(d.version(), "1.4", "128-bit RC4 is PDF 1.4, the header the plain file has");
}

#[test]
fn aes256_writes_v5_r6_and_declares_the_needed_version() {
    let security = PdfSecurity { open: Some(pw("open")), permissions: Some((pw("limits"), PdfLimits::default())), encryption: PdfEncryption::Aes256 };
    let bytes = protect(&security);
    let (v, r, length, p) = encrypt_values(&bytes, Some("open"));
    assert_eq!((v, r, length, p), (5, 6, 256, -3904));
    let d = open(&bytes, Some("limits")).expect("owner");
    assert_eq!(d.version(), "1.7", "AES-256 needs PDF 1.7 with Adobe extension level 8");
    assert!(bytes.starts_with(b"%PDF-1.7"));
    assert!(bytes.windows(15).any(|w| w == b"/ExtensionLevel"), "the Adobe extension is declared");
    assert!(hayro_render(&bytes, Some("open")) == Ok(plain_render()), "hayro shows the plain page");
    assert_eq!(PdfEncryption::Aes256.declared_version(), "PDF 1.7");
    assert_eq!(PdfEncryption::Rc4_128.declared_version(), "PDF 1.4");
    // Metadata is encrypted unless asked.
    assert!(d.security().expect("encrypted").encrypts_metadata());
    let plain = limits_only("limits", PdfLimits { plain_metadata: true, ..Default::default() }, PdfEncryption::Aes256);
    let d = open(&protect(&plain), None).expect("opens freely");
    assert!(!d.security().expect("encrypted").encrypts_metadata());
}

#[test]
fn a_pdf_without_security_is_not_encrypted() {
    let bytes = crate::export(&doc(Vec::new()), "a.pdf", &ExportOptions::default()).expect("plain").bytes;
    assert!(!bytes.windows(8).any(|w| w == b"/Encrypt"), "a plain PDF has no /Encrypt");
    assert!(open(&bytes, None).expect("opens without a password").security().is_none());
}

#[test]
fn export_encrypts_a_pdf_with_security() {
    let opts = ExportOptions { pdf_security: Some(open_only("s3cret", PdfEncryption::Aes256)), ..ExportOptions::default() };
    let bytes = crate::export(&doc(Vec::new()), "a.pdf", &opts).expect("protected").bytes;
    assert!(matches!(open(&bytes, None), Err(CosError::NeedsPassword)));
    assert!(hayro_render(&bytes, Some("s3cret")) == Ok(plain_render()), "hayro shows the plain page");
    // Two saves draw fresh keys.
    let again = crate::export(&doc(Vec::new()), "a.pdf", &opts).expect("protected").bytes;
    assert_ne!(bytes, again, "each save takes fresh entropy");
    // Other formats ignore it.
    let png = crate::export(&doc(Vec::new()), "a.png", &opts).expect("png").bytes;
    assert_eq!(png, crate::export(&doc(Vec::new()), "a.png", &ExportOptions::default()).expect("png").bytes);
}

#[test]
fn notes_stay_in_the_file_after_encryption() {
    let note = Note { text: "hello".into(), author: "A".into(), position: [5.0, 5.0], popup: [10.0, 5.0, 30.0, 25.0], ..Default::default() };
    let d = doc(vec![note]);
    let plain = crate::export(&d, "n.pdf", &ExportOptions::default()).expect("plain").bytes;
    assert_eq!(crate::pdf::read_notes(&plain).expect("notes").0.len(), 1, "the plain file has the note");
    let opts = ExportOptions { pdf_security: Some(limits_only("owner", PdfLimits::default(), PdfEncryption::Aes256)), ..ExportOptions::default() };
    let bytes = crate::export(&d, "n.pdf", &opts).expect("protected").bytes;
    // lopdf decrypts a file that opens without a password while loading it.
    let l = lopdf::Document::load_mem(&bytes).expect("lopdf");
    let page = *l.get_pages().values().next().expect("a page");
    let annots = l.get_dictionary(page).expect("page").get(b"Annots").expect("annotations");
    let annots = match annots {
        lopdf::Object::Array(a) => a.clone(),
        lopdf::Object::Reference(r) => l.get_object(*r).expect("annots").as_array().expect("array").clone(),
        other => panic!("{other:?}"),
    };
    let texts: Vec<Vec<u8>> = annots
        .iter()
        .filter_map(|a| a.as_reference().ok())
        .filter_map(|r| l.get_dictionary(r).ok())
        .filter_map(|d| d.get(b"Contents").ok().and_then(|c| c.as_str().ok()).map(<[u8]>::to_vec))
        .collect();
    // UTF-16BE with its byte order mark, as the writer stores note text.
    let hello: Vec<u8> = [0xFE, 0xFF].into_iter().chain("hello".encode_utf16().flat_map(u16::to_be_bytes)).collect();
    assert_eq!(texts, vec![hello], "the note's text decrypts");
}

#[test]
fn empty_equal_and_missing_passwords_are_refused() {
    let none = PdfSecurity::default();
    assert_eq!(none.problem(), Some(SecurityProblem::NoPassword));
    assert_eq!(open_only("", PdfEncryption::Aes256).problem(), Some(SecurityProblem::EmptyOpenPassword));
    assert_eq!(limits_only("", PdfLimits::default(), PdfEncryption::Rc4_128).problem(), Some(SecurityProblem::EmptyPermissionsPassword));
    // A soft hyphen alone is nothing to SASLprep (RFC 4013 maps it to nothing).
    assert_eq!(open_only("\u{ad}", PdfEncryption::Aes256).problem(), Some(SecurityProblem::EmptyOpenPassword));
    let same = |a: &str, b: &str, e| PdfSecurity { open: Some(pw(a)), permissions: Some((pw(b), PdfLimits::default())), encryption: e };
    assert_eq!(same("abc", "abc", PdfEncryption::Aes256).problem(), Some(SecurityProblem::SamePasswords));
    // RC4 keeps 32 bytes: a longer password would open the file with its first 32, so it is refused.
    let long = "0123456789abcdef0123456789abcdef";
    assert_eq!(same(&format!("{long}x"), &format!("{long}y"), PdfEncryption::Rc4_128).problem(), Some(SecurityProblem::Rc4DropsCharacters));
    assert_eq!(open_only(long, PdfEncryption::Rc4_128).problem(), None, "32 characters fit");
    assert_eq!(same(&format!("{long}x"), &format!("{long}y"), PdfEncryption::Aes256).problem(), None);
    assert_eq!(same("abc", "abd", PdfEncryption::Rc4_128).problem(), None);
    let rc4_plain = limits_only("x", PdfLimits { plain_metadata: true, ..Default::default() }, PdfEncryption::Rc4_128);
    assert_eq!(rc4_plain.problem(), Some(SecurityProblem::PlainMetadataNeedsAes));
    // RC4 keeps PDFDocEncoding only: a password it would shorten is refused, not written weaker than typed.
    for typed in ["abc\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c}", "\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c}"] {
        assert_eq!(open_only(typed, PdfEncryption::Rc4_128).problem(), Some(SecurityProblem::Rc4DropsCharacters), "{typed}");
        assert_eq!(open_only(typed, PdfEncryption::Aes256).problem(), None, "{typed}");
    }
    assert_eq!(open_only("caf\u{e9}", PdfEncryption::Rc4_128).problem(), None, "Latin-1 letters are kept");
}

#[test]
fn a_refused_security_writes_nothing_and_never_names_the_password() {
    let same = PdfSecurity { open: Some(pw("hunter2")), permissions: Some((pw("hunter2"), PdfLimits::default())), encryption: PdfEncryption::Aes256 };
    let e = protect_with_entropy(plain_pdf(), &same, &ENTROPY).expect_err("refused").to_string();
    assert!(!e.contains("hunter2"), "{e}");
    assert!(e.contains("different"), "{e}");
    let opts = ExportOptions { pdf_security: Some(same), ..ExportOptions::default() };
    let e = crate::export(&doc(Vec::new()), "a.pdf", &opts).expect_err("refused").to_string();
    assert!(!e.contains("hunter2"), "{e}");
    // Not a PDF: nothing to encrypt, and the input is not echoed either.
    let e = protect_with_entropy(b"not a pdf".to_vec(), &open_only("hunter2", PdfEncryption::Aes256), &ENTROPY).expect_err("not a PDF");
    assert!(matches!(e, IoError::Unsupported(_)));
    assert!(!e.to_string().contains("hunter2"));
}

#[test]
fn debug_output_never_shows_a_password() {
    let security = PdfSecurity { open: Some(pw("hunter2")), permissions: Some((pw("swordfish"), PdfLimits::default())), encryption: PdfEncryption::Rc4_128 };
    let opts = ExportOptions { pdf_security: Some(security.clone()), ..ExportOptions::default() };
    for text in [format!("{security:?}"), format!("{opts:?}"), format!("{:#?}", security)] {
        assert!(!text.contains("hunter2") && !text.contains("swordfish"), "{text}");
        assert!(text.contains("<hidden>"), "{text}");
    }
}

#[test]
fn pdf_x_with_security_is_refused() {
    let x = crate::PdfX {
        standard: crate::PdfXStandard::X4,
        profile: craft_cms::Builtin::CoatedCmyk.profile().to_bytes(),
        source: None,
        convert: true,
        intent: craft_cms::Intent::RelativeColorimetric,
        bpc: true,
        bleed_pt: 0.0,
    };
    let opts =
        ExportOptions { pdf: crate::PdfOptions { x: Some(x) }, pdf_security: Some(open_only("s3cret", PdfEncryption::Aes256)), ..ExportOptions::default() };
    let e = crate::export(&doc(Vec::new()), "x.pdf", &opts).expect_err("refused").to_string();
    assert!(e.contains("PDF/X"), "{e}");
}

#[test]
fn ids_round_trip() {
    for p in PdfPrinting::ALL {
        assert_eq!(PdfPrinting::from_id(p.id()), Some(p));
    }
    for c in PdfChanges::ALL {
        assert_eq!(PdfChanges::from_id(c.id()), Some(c));
    }
    for e in PdfEncryption::ALL {
        assert_eq!(PdfEncryption::from_id(e.id()), Some(e));
    }
    assert_eq!(PdfEncryption::default(), PdfEncryption::Aes256);
}
