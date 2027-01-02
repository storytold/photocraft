//! PDF/X: identification, output intent, boxes, colour and what a save refuses.

use super::*;
use crate::pdf::tests::{check_structure, doc, has, solid, stream_after};
use photocraft_color::SampleType;
use photocraft_doc::{Layer, LayerContent, Size};
use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

/// The PDF/X file of `o` through the exporter every save uses.
fn save(d: &Document, o: &PdfOptions, ctl: &Interrupt) -> std::result::Result<ExportResult, IoError> {
    export(d, o.x.as_ref().expect("a PDF/X answer"), ctl)
}

/// The built-in CMYK profile relabelled ICC v2.1, so PDF/X-1a takes it: the structure tests need
/// a v2 output profile and the repository ships none.
fn v2_cmyk() -> std::sync::Arc<Vec<u8>> {
    let mut b = craft_cms::Builtin::CoatedCmyk.profile().to_bytes().to_vec();
    b[8] = 2;
    b[9] = 0x10;
    std::sync::Arc::new(b)
}

fn pdfx(standard: PdfXStandard, source: Option<std::sync::Arc<Vec<u8>>>, convert: bool, bleed_pt: f64) -> PdfOptions {
    PdfOptions {
        x: Some(PdfX {
            standard,
            condition: PdfXCondition::UNNAMED,
            profile: v2_cmyk(),
            source,
            convert,
            intent: craft_cms::Intent::RelativeColorimetric,
            bpc: true,
            bleed_pt,
        }),
    }
}

fn x1a(source: Option<std::sync::Arc<Vec<u8>>>, bleed_pt: f64) -> PdfOptions {
    pdfx(PdfXStandard::X1a2001, source, true, bleed_pt)
}

#[test]
fn x1a_writes_pdf_1_3_with_the_output_intent_boxes_and_identification() {
    let mut d = doc(ColorMode::Rgb);
    d.size = Size { width: 300, height: 150 };
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    d.layers = vec![Layer::new("Paper", LayerContent::Raster(solid(fmt, 0, 0, 300, 150, &[1.0, 1.0, 1.0, 1.0])))].into();
    d.resolution_dpi = 300.0;
    let out = crate::export(&d, "out.pdf", &crate::ExportOptions { pdf: x1a(None, 9.0), ..Default::default() }).unwrap();
    let pdf = &out.bytes;
    check_structure(pdf);
    assert!(pdf.starts_with(b"%PDF-1.3\n"), "PDF/X-1a:2001 is PDF 1.3");
    assert!(has(pdf, "/GTS_PDFXVersion (PDF/X-1:2001) /GTS_PDFXConformance (PDF/X-1a:2001)"));
    assert!(has(pdf, "/Trapped /False"));
    assert!(has(pdf, "/OutputIntents [<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier (Custom)"));
    assert!(has(pdf, "/DestOutputProfile 6 0 R"));
    assert!(has(pdf, "/MediaBox [0 0 72.00 36.00] /BleedBox [0 0 72.00 36.00] /TrimBox [9.00 9.00 63.00 27.00]"), "the bleed sits inside the page");
    assert!(has(pdf, "/ColorSpace /DeviceCMYK"), "RGB is converted to the output condition");
    assert!(!has(pdf, "/ICCBased") && !has(pdf, "/DeviceRGB"), "only device CMYK colour");
    assert!(!has(pdf, "/Font"), "no font, so none left unembedded");
    assert!(has(pdf, "/Info 7 0 R /ID [<"), "the trailer names the info dictionary and the file");
    assert_eq!(stream_after(pdf, "/N 4 /Filter"), *v2_cmyk(), "the output profile is embedded whole");
    let img = stream_after(pdf, "/Subtype /Image");
    assert!(img.iter().all(|&v| v == 0), "white paper is no ink");
    assert!(out.warnings.iter().any(|w| w.contains("converted")), "{:?}", out.warnings);
}

#[test]
fn x1a_keeps_a_cmyk_documents_numbers() {
    let mut d = doc(ColorMode::Cmyk);
    let fmt = PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true);
    d.layers = vec![Layer::new("Ink", LayerContent::Raster(solid(fmt, 0, 0, 4, 2, &[1.0, 0.5, 0.0, 0.2, 1.0])))].into();
    let out = save(&d, &x1a(None, 0.0), &Interrupt::NONE).unwrap();
    let img = stream_after(&out.bytes, "/Subtype /Image");
    assert_eq!(&img[..4], &[255, 128, 0, 51], "no conversion");
    assert!(!out.warnings.iter().any(|w| w.contains("converted")));
}

#[test]
fn x1a_converts_a_cmyk_document_from_another_condition() {
    let d = doc(ColorMode::Cmyk);
    let other = craft_cms::Builtin::CoatedCmyk.profile().to_bytes();
    let out = save(&d, &x1a(Some(other), 0.0), &Interrupt::NONE).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("converted")), "{:?}", out.warnings);
}

#[test]
fn x1a_keeps_gray_as_device_gray() {
    let out = save(&doc(ColorMode::Grayscale), &x1a(None, 0.0), &Interrupt::NONE).unwrap();
    assert!(has(&out.bytes, "/ColorSpace /DeviceGray"));
    assert!(has(&out.bytes, "/GTS_PDFXConformance (PDF/X-1a:2001)"));
}

#[test]
fn x1a_refuses_what_it_cant_write() {
    let d = doc(ColorMode::Rgb);
    let v4 = PdfOptions { x: Some(PdfX { profile: craft_cms::Builtin::CoatedCmyk.profile().to_bytes(), ..x1a(None, 0.0).x.unwrap() }) };
    let e = save(&d, &v4, &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("version 2"), "{e}");
    let rgb = PdfOptions { x: Some(PdfX { profile: craft_cms::Builtin::Srgb.profile().to_bytes(), ..x1a(None, 0.0).x.unwrap() }) };
    assert!(save(&d, &rgb, &Interrupt::NONE).unwrap_err().to_string().contains("CMYK"));
    // The 4 × 2 px page at 72 dpi is 4 × 2 pt: a 1 pt bleed leaves nothing to trim.
    assert!(save(&d, &x1a(None, 1.0), &Interrupt::NONE).unwrap_err().to_string().contains("bleed"));
    assert!(save(&doc(ColorMode::Lab), &x1a(None, 0.0), &Interrupt::NONE).is_err());
}

#[test]
fn file_ids_take_the_info_values() {
    assert_eq!(file_id(b"abc", &["t"], 1).len(), 32);
    assert_ne!(file_id(b"abc", &["a"], 1), file_id(b"abc", &["b"], 1), "the title changes the id");
    assert_ne!(file_id(b"abc", &["ab", "c"], 1), file_id(b"abc", &["a", "bc"], 1), "values are kept apart");
}

/// `bytes` relabelled ICC v2.1 (the repository ships no v2 profile); only the version is read.
fn as_v2(p: &craft_cms::Profile) -> std::sync::Arc<Vec<u8>> {
    let mut b = p.to_bytes().to_vec();
    b[8] = 2;
    b[9] = 0x10;
    std::sync::Arc::new(b)
}

/// The text between `open` and the next `close` in `pdf`.
fn between(pdf: &[u8], open: &str, close: &str) -> String {
    let s = String::from_utf8_lossy(pdf);
    let at = s.find(open).expect(open) + open.len();
    s[at..].split(close).next().unwrap().to_string()
}

#[test]
fn x3_keeps_icc_tagged_rgb_for_the_printer_to_convert() {
    let mut d = doc(ColorMode::Rgb);
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    d.layers = vec![Layer::new("Red", LayerContent::Raster(solid(fmt, 0, 0, 4, 2, &[1.0, 0.0, 0.0, 1.0])))].into();
    let srgb = as_v2(craft_cms::Builtin::Srgb.profile());
    let out = save(&d, &pdfx(PdfXStandard::X3_2002, Some(srgb.clone()), false, 0.0), &Interrupt::NONE).unwrap();
    let pdf = &out.bytes;
    check_structure(pdf);
    assert!(
        pdf.starts_with(
            b"%PDF-1.3
"
        ),
        "PDF/X-3:2002 is PDF 1.3"
    );
    assert!(has(pdf, "/GTS_PDFXVersion (PDF/X-3:2002) >>"), "no conformance key: that is PDF/X-1a's");
    assert!(has(pdf, "/S /GTS_PDFX") && has(pdf, "/DestOutputProfile 6 0 R"));
    assert!(has(pdf, "/ColorSpace [/ICCBased 8 0 R]"), "the image keeps its RGB, tagged");
    assert!(has(pdf, "/N 3 /Alternate /DeviceRGB"));
    assert!(!has(pdf, "/ColorSpace /DeviceRGB"), "never untagged RGB");
    assert_eq!(stream_after(pdf, "/N 3 /Alternate"), *srgb, "the document's profile embedded whole");
    assert_eq!(&stream_after(pdf, "/Subtype /Image")[..3], &[255, 0, 0], "the numbers are the document's");
    assert!(!has(pdf, "/Metadata"), "XMP is PDF/X-4's");
    assert!(!out.warnings.iter().any(|w| w.contains("converted")));
}

#[test]
fn x3_converts_to_the_output_condition_when_asked() {
    let srgb = as_v2(craft_cms::Builtin::Srgb.profile());
    let out = save(&doc(ColorMode::Rgb), &pdfx(PdfXStandard::X3_2002, Some(srgb), true, 0.0), &Interrupt::NONE).unwrap();
    check_structure(&out.bytes);
    assert!(has(&out.bytes, "/ColorSpace /DeviceCMYK") && !has(&out.bytes, "/ICCBased"));
    assert!(out.warnings.iter().any(|w| w.contains("PDF/X-3:2002: colour converted")), "{:?}", out.warnings);
}

#[test]
fn x3_refuses_version_4_profiles_pdf_1_3_cant_hold() {
    let d = doc(ColorMode::Rgb);
    // The built-in sRGB is ICC v4: it can't be embedded, only converted from.
    let v4 = craft_cms::Builtin::Srgb.profile().to_bytes();
    let e = save(&d, &pdfx(PdfXStandard::X3_2002, Some(v4.clone()), false, 0.0), &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.starts_with("unsupported") || e.contains("PDF/X-3:2002"), "{e}");
    assert!(e.contains("can't embed") && e.contains("save PDF/X-4"), "{e}");
    assert!(save(&d, &pdfx(PdfXStandard::X3_2002, Some(v4), true, 0.0), &Interrupt::NONE).is_ok(), "converting from it is fine");
    let mut opts = pdfx(PdfXStandard::X3_2002, None, true, 0.0);
    if let Some(x) = &mut opts.x {
        x.profile = craft_cms::Builtin::CoatedCmyk.profile().to_bytes();
    }
    let e = save(&d, &opts, &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("ICC version 2 and") && e.contains("save PDF/X-4"), "{e}");
}

#[test]
fn x4_writes_pdf_1_6_with_matching_xmp_and_takes_version_4_profiles() {
    let mut d = doc(ColorMode::Rgb);
    d.name = "Plakat Köln & Co.psd".into();
    let mut opts = pdfx(PdfXStandard::X4, Some(craft_cms::Builtin::Srgb.profile().to_bytes()), false, 0.0);
    if let Some(x) = &mut opts.x {
        x.profile = craft_cms::Builtin::CoatedCmyk.profile().to_bytes();
    }
    let x = opts.x.as_ref().unwrap();
    let out = export_x(&d, x, 1_760_000_000, &Interrupt::NONE).unwrap();
    let pdf = &out.bytes;
    check_structure(pdf);
    assert!(
        pdf.starts_with(
            b"%PDF-1.6
"
        ),
        "PDF/X-4 is PDF 1.6"
    );
    assert!(has(pdf, "/GTS_PDFXVersion (PDF/X-4) >>"));
    assert!(has(pdf, "/ColorSpace [/ICCBased 8 0 R]"), "v4 RGB stays tagged");
    assert!(has(pdf, "/Metadata 9 0 R"));
    assert_eq!(stream_after(pdf, "/N 4 /Filter"), *craft_cms::Builtin::CoatedCmyk.profile().to_bytes(), "a v4 output profile");
    // Info and XMP agree, as PDF/X-4 preflight checks.
    assert!(has(pdf, "/CreationDate (D:20251009085320+00'00') /ModDate (D:20251009085320+00'00')"));
    let xmp = between(pdf, "/Subtype /XML", "endstream");
    assert!(xmp.contains("<xmp:CreateDate>2025-10-09T08:53:20+00:00</xmp:CreateDate>"), "{xmp}");
    assert!(xmp.contains("<pdfxid:GTS_PDFXVersion>PDF/X-4</pdfxid:GTS_PDFXVersion>"));
    assert!(xmp.contains("<pdf:Trapped>False</pdf:Trapped>") && has(pdf, "/Trapped /False"));
    assert!(xmp.contains("<xmpMM:VersionID>1</xmpMM:VersionID>") && xmp.contains("<xmpMM:RenditionClass>default</xmpMM:RenditionClass>"));
    assert!(xmp.contains("<xmpMM:DocumentID>uuid:"));
    assert!(xmp.contains(">Plakat Köln &amp; Co</rdf:li>"), "{xmp}");
    let title: String = "Plakat Köln & Co".encode_utf16().map(|u| format!("{u:04X}")).collect();
    assert!(has(pdf, &format!("/Title <FEFF{title}>")), "a non-ASCII title as UTF-16, not question marks");
    assert!(has(pdf, "/Type /Metadata /Subtype /XML /Length"), "the packet is not compressed");
}

#[test]
fn every_standard_keeps_a_cmyk_documents_numbers_in_its_condition() {
    let mut d = doc(ColorMode::Cmyk);
    let fmt = PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true);
    d.layers = vec![Layer::new("Ink", LayerContent::Raster(solid(fmt, 0, 0, 4, 2, &[0.2, 0.4, 0.6, 0.8, 1.0])))].into();
    for standard in PdfXStandard::ALL {
        for convert in [true, false] {
            let out = save(&d, &pdfx(standard, None, convert, 0.0), &Interrupt::NONE).unwrap();
            check_structure(&out.bytes);
            assert!(has(&out.bytes, "/ColorSpace /DeviceCMYK"), "{standard:?}");
            assert_eq!(&stream_after(&out.bytes, "/Subtype /Image")[..4], &[51, 102, 153, 204], "{standard:?}");
        }
    }
}

#[test]
fn standards_round_trip_their_ids() {
    for s in PdfXStandard::ALL {
        assert_eq!(PdfXStandard::from_id(s.id()), Some(s));
    }
    assert_eq!(PdfXStandard::from_id("X4"), Some(PdfXStandard::X4));
    assert_eq!(PdfXStandard::from_id("x4-2008"), Some(PdfXStandard::X4), "steps recorded before the 2010 edition play");
    assert_eq!(PdfXStandard::from_id("x3"), Some(PdfXStandard::X3_2002));
    assert_eq!(PdfXStandard::from_id("x5"), None);
    assert_eq!(pdf_text("abc"), "(abc)");
    assert_eq!(pdf_text("é"), "<FEFF00E9>");
}

/// `bytes` with its header patched at `at`; the data differs, the description doesn't.
fn patched(bytes: &[u8], at: usize, with: &[u8]) -> std::sync::Arc<Vec<u8>> {
    let mut b = bytes.to_vec();
    b[at..at + with.len()].copy_from_slice(with);
    std::sync::Arc::new(b)
}

#[test]
fn the_output_profile_must_be_a_printer_profile_of_version_2_or_4() {
    let d = doc(ColorMode::Rgb);
    let with = |profile: std::sync::Arc<Vec<u8>>, standard| {
        let mut o = pdfx(standard, None, true, 0.0);
        if let Some(x) = &mut o.x {
            x.profile = profile;
        }
        save(&d, &o, &Interrupt::NONE)
    };
    // A CMYK colour-space profile, not an output (printer) one.
    let e = with(patched(&v2_cmyk(), 12, b"spac"), PdfXStandard::X4).unwrap_err().to_string();
    assert!(e.contains("printer (output) profile"), "{e}");
    // There is no ICC version 3: PDF/X-4 takes 2 and 4 only.
    let e = with(patched(&v2_cmyk(), 8, &[3]), PdfXStandard::X4).unwrap_err().to_string();
    assert!(e.contains("version 3"), "{e}");
    assert!(with(patched(&v2_cmyk(), 8, &[4]), PdfXStandard::X4).is_ok());
    assert!(with(patched(&v2_cmyk(), 8, &[4]), PdfXStandard::X3_2002).is_err());
}

/// A profile that is only a header describes no colour, also where the numbers are kept and nothing
/// is converted with it.
#[test]
fn a_profile_without_tables_is_refused() {
    let header = |profile: &[u8]| {
        let mut b = profile[..128].to_vec();
        b.extend([0; 4]);
        b[..4].copy_from_slice(&132_u32.to_be_bytes());
        std::sync::Arc::new(b)
    };
    let printer = header(&v2_cmyk());
    assert!(craft_cms::Profile::parse(&printer).is_ok(), "the parser takes it");
    for mode in [ColorMode::Cmyk, ColorMode::Grayscale, ColorMode::Rgb] {
        let mut o = pdfx(PdfXStandard::X3_2002, None, true, 0.0);
        o.x.as_mut().unwrap().profile = printer.clone();
        let e = save(&doc(mode), &o, &Interrupt::NONE).unwrap_err().to_string();
        assert!(e.contains("no color tables"), "{mode:?}: {e}");
    }
    let source = header(&as_v2(craft_cms::Builtin::Srgb.profile()));
    for convert in [false, true] {
        let e = save(&doc(ColorMode::Rgb), &pdfx(PdfXStandard::X3_2002, Some(source.clone()), convert, 0.0), &Interrupt::NONE).unwrap_err().to_string();
        assert!(e.contains("can't describe its colour"), "convert {convert}: {e}");
    }
}

#[test]
fn no_conversion_keeps_a_gray_documents_own_profile() {
    let gray = as_v2(craft_cms::Builtin::SGray.profile());
    let out = save(&doc(ColorMode::Grayscale), &pdfx(PdfXStandard::X3_2002, Some(gray.clone()), false, 0.0), &Interrupt::NONE).unwrap();
    check_structure(&out.bytes);
    assert!(has(&out.bytes, "/ColorSpace [/ICCBased 8 0 R]") && has(&out.bytes, "/N 1 /Alternate /DeviceGray"));
    assert_eq!(stream_after(&out.bytes, "/N 1 /Alternate"), *gray);
}

#[test]
fn characters_xml_cant_hold_leave_the_title_in_info_and_xmp() {
    let mut d = doc(ColorMode::Rgb);
    d.name = "Plakat\tTour\u{FFFE}Live\u{FFFF}\n.psd".into();
    let opts = pdfx(PdfXStandard::X4, None, true, 0.0);
    let out = export_x(&d, opts.x.as_ref().unwrap(), 0, &Interrupt::NONE).unwrap();
    assert!(has(&out.bytes, "/Title (Plakat Tour Live)"));
    assert!(between(&out.bytes, "/Subtype /XML", "endstream").contains(">Plakat Tour Live</rdf:li>"));
}

#[test]
fn the_output_condition_is_custom_with_its_profile_embedded() {
    // A profile's name can't prove the press condition it was made for, so none is claimed.
    let out = save(&doc(ColorMode::Rgb), &x1a(None, 0.0), &Interrupt::NONE).unwrap();
    let condition = craft_cms::Profile::parse(&v2_cmyk()).unwrap().description;
    assert!(has(
        &out.bytes,
        &format!("/OutputConditionIdentifier (Custom) /OutputCondition {} /Info {} /DestOutputProfile", pdf_text(&condition), pdf_text(&condition))
    ));
    assert!(!has(&out.bytes, "/RegistryName"), "Custom is no registry entry");
    assert!(has(&out.bytes, "/DestOutputProfile 6 0 R"), "Custom needs the embedded profile");
}

/// The 2003 editions are PDF 1.4 and name themselves in the version key alone; like the older ones
/// they take ICC version 2 only.
#[test]
fn the_2003_editions_identify_themselves_and_take_version_2_profiles() {
    for (standard, version) in [(PdfXStandard::X1a2003, "PDF/X-1a:2003"), (PdfXStandard::X3_2003, "PDF/X-3:2003")] {
        let mut opts = pdfx(standard, None, true, 0.0);
        let pdf = save(&doc(ColorMode::Rgb), &opts, &Interrupt::NONE).unwrap().bytes;
        check_structure(&pdf);
        assert!(pdf.starts_with(b"%PDF-1.4"), "{version}");
        assert!(has(&pdf, &format!("/GTS_PDFXVersion ({version}) >>")), "{version}");
        assert!(!has(&pdf, "/GTS_PDFXConformance") && !has(&pdf, "/SMask"), "{version}");
        if let Some(x) = &mut opts.x {
            x.profile = craft_cms::Builtin::CoatedCmyk.profile().to_bytes();
        }
        let e = save(&doc(ColorMode::Rgb), &opts, &Interrupt::NONE).unwrap_err().to_string();
        assert!(e.contains(version) && e.contains("version 2"), "{e}");
    }
}

/// The names given for the output condition go into the output intent and the file's id; a registry
/// without an identifier would claim that `Custom` is one of its entries.
#[test]
fn the_output_intent_takes_the_names_given_for_the_condition() {
    let written = |condition: PdfXCondition| {
        let opts = PdfOptions { x: Some(PdfX { condition, ..x1a(None, 0.0).x.unwrap() }) };
        export_x(&doc(ColorMode::Rgb), opts.x.as_ref().unwrap(), 7, &Interrupt::NONE).unwrap().bytes
    };
    let named = PdfXCondition { text: Some("Köln (matt)".into()), identifier: Some("FOGRA39".into()), registry: Some("http://www.color.org".into()) };
    let pdf = written(named.clone());
    check_structure(&pdf);
    assert!(has(&pdf, "/OutputConditionIdentifier (FOGRA39)") && has(&pdf, "/RegistryName (http://www.color.org)"));
    assert!(has(&pdf, &format!("/OutputCondition {}", pdf_text("Köln (matt)"))));
    assert!(has(&pdf, "/DestOutputProfile 6 0 R"), "the profile stays embedded");
    let id = |pdf: &[u8]| between(pdf, "/ID [<", ">");
    assert_ne!(id(&pdf), id(&written(PdfXCondition { identifier: Some("FOGRA51".into()), ..named.clone() })), "another condition is another file");
    for identifier in [None, Some("Custom".to_owned())] {
        let unlisted = written(PdfXCondition { identifier, ..named.clone() });
        assert!(has(&unlisted, "/OutputConditionIdentifier (Custom)") && !has(&unlisted, "/RegistryName"));
    }
}

#[test]
fn a_device_link_document_profile_is_never_embedded() {
    let link = patched(&as_v2(craft_cms::Builtin::Srgb.profile()), 12, b"link");
    let e = save(&doc(ColorMode::Rgb), &pdfx(PdfXStandard::X3_2002, Some(link), false, 0.0), &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("DeviceLink"), "{e}");
    let abstract_ = patched(&as_v2(craft_cms::Builtin::Srgb.profile()), 12, b"abst");
    let e = save(&doc(ColorMode::Rgb), &pdfx(PdfXStandard::X3_2002, Some(abstract_), false, 0.0), &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("Abstract"), "{e}");
}

#[test]
fn a_non_ascii_output_condition_survives_as_text() {
    assert_eq!(pdf_text("Druckerei Köln"), format!("<FEFF{}>", "Druckerei Köln".encode_utf16().map(|u| format!("{u:04X}")).collect::<String>()));
    assert_eq!(pdf_text("ISO Coated v2 (ECI)"), r"(ISO Coated v2 \(ECI\))", "ASCII keeps its literal form");
}

#[test]
fn the_file_id_changes_with_the_bleed_and_the_profile() {
    let d = doc(ColorMode::Rgb);
    let id = |o: &PdfOptions| {
        let out = export_x(&d, o.x.as_ref().unwrap(), 7, &Interrupt::NONE).unwrap();
        between(&out.bytes, "/ID [<", ">")
    };
    let mut other = x1a(None, 0.0);
    if let Some(x) = &mut other.x {
        x.profile = patched(&x.profile, 64, &[1]);
    }
    assert_ne!(id(&x1a(None, 0.0)), id(&x1a(None, 0.5)), "bleed");
    assert_ne!(id(&x1a(None, 0.0)), id(&other), "profile bytes");
    assert_eq!(id(&x1a(None, 0.0)), id(&x1a(None, 0.0)), "the same save, the same id");
}

/// Absolute colorimetric keeps the source's paper white as the CMS converts it (that is the
/// intent's point); the other intents still map paper white to no ink.
#[test]
fn absolute_colorimetric_keeps_the_simulated_paper_white() {
    use craft_cms::{Builtin, Intent, Transform};
    let mut src = Builtin::Srgb.profile().clone();
    src.white_point = [0.6, 0.65, 0.5];
    let src = src.with_encoded_bytes();
    let dst = Builtin::CoatedCmyk.profile().clone();
    let mut expected = [0.0f32; 4];
    Transform::new(&src, &dst, Intent::AbsoluteColorimetric, true).unwrap().convert_f32(&[1.0, 1.0, 1.0], 3, &mut expected, 4, false).unwrap();
    let expected: Vec<u8> = expected.iter().map(|v| to8(*v)).collect();
    assert!(expected.iter().any(|&v| v > 0), "the probe has a tinted paper white: {expected:?}");
    let export = |intent| {
        let mut o = pdfx(PdfXStandard::X4, Some(src.to_bytes()), true, 0.0);
        if let Some(x) = &mut o.x {
            x.profile = dst.to_bytes();
            x.intent = intent;
        }
        let out = save(&doc(ColorMode::Rgb), &o, &Interrupt::NONE).unwrap();
        stream_after(&out.bytes, "/Subtype /Image")[..4].to_vec()
    };
    assert_eq!(export(Intent::AbsoluteColorimetric), expected, "the simulated paper white");
    assert_eq!(export(Intent::RelativeColorimetric), [0, 0, 0, 0], "paper white is no ink");
}

/// A bleed that leaves a trim only before rounding to the written 0.01 pt is refused, on either
/// axis; an ordinary bleed writes a positive trim box.
#[test]
fn the_trim_box_stays_positive_as_written() {
    // The 4 × 2 px page at 72 dpi is 4 × 2 pt: 0.999 pt leaves 0.002 pt of height, 0.00 written.
    let e = save(&doc(ColorMode::Rgb), &x1a(None, 0.999), &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("leaves no trim"), "{e}");
    let mut tall = doc(ColorMode::Rgb);
    tall.size = Size { width: 2, height: 4 };
    let e = save(&tall, &x1a(None, 0.999), &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("leaves no trim"), "width: {e}");
    let out = save(&doc(ColorMode::Rgb), &x1a(None, 0.5), &Interrupt::NONE).unwrap();
    assert!(has(&out.bytes, "/TrimBox [0.50 0.50 3.50 1.50]"));
    // On a page 3 pt high both edges can round to the same 0.01 pt: 1.495 pt from each side.
    let mut three = doc(ColorMode::Rgb);
    three.size = Size { width: 30, height: 3 };
    let bleed = |mm: f64| x1a(None, millimetres_to_points(mm));
    let e = save(&three, &bleed(0.5274027777777778), &Interrupt::NONE).unwrap_err().to_string();
    assert!(e.contains("leaves no trim"), "{e}");
    let out = save(&three, &bleed(0.5), &Interrupt::NONE).unwrap();
    assert!(has(&out.bytes, "/TrimBox [1.42 1.42 28.58 1.58]"), "a trim that is still positive is written");
}

/// A page higher than one band of tile rows keeps every row, in order, converted or not.
#[test]
fn a_page_of_several_bands_keeps_its_rows() {
    let mut d = doc(ColorMode::Rgb);
    let (w, h) = (3, photocraft_geom::TILE_SIZE + 9);
    d.size = Size { width: w as u32, height: h as u32 };
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    let mut page = solid(fmt, 0, 0, w, h, &[1.0, 1.0, 1.0, 1.0]);
    let row = [0.0f32, 0.0, 0.0, 1.0].repeat(w as usize);
    page.write_region(Rect::new(0, h - 1, w, h), &row);
    d.layers = vec![Layer::new("Page", LayerContent::Raster(page))].into();
    for (options, channels) in [(x1a(None, 0.0), 4), (pdfx(PdfXStandard::X4, None, false, 0.0), 3)] {
        let img = stream_after(&save(&d, &options, &Interrupt::NONE).unwrap().bytes, "/Subtype /Image");
        let row = w as usize * channels;
        assert_eq!(img.len(), row * h as usize);
        let (paper, last) = img.split_at(img.len() - row);
        assert!(paper.iter().all(|v| Some(v) == paper.first()), "blank above the last row");
        assert!(last.iter().any(|v| Some(v) != paper.first()), "the dark row stays the last one");
    }
}

#[test]
fn pdf_x_keeps_text_in_the_image_without_a_font() {
    use photocraft_doc::TextLayer;
    // A plain PDF draws this top text layer as vectors with a selection font; PDF/X-1a can't hold
    // an unembedded font or RGB vectors, so there it stays in the converted image.
    let mut d = doc(ColorMode::Rgb);
    d.layers.push(Layer::new("Text", LayerContent::Text(TextLayer { text: "Print".into(), size_pt: 12.0, ..Default::default() })));
    assert!(has(&crate::pdf::export(&d, true, &Interrupt::NONE).unwrap().bytes, "/FSelect"));
    let pdf = save(&d, &x1a(None, 0.5), &Interrupt::NONE).unwrap().bytes;
    assert!(!has(&pdf, "/Font") && !has(&pdf, "/FSelect") && !has(&pdf, "/Type3"));
    let content = String::from_utf8(stream_after(&pdf, "/Contents 4 0 R")).unwrap();
    assert!(!content.contains("BT") && !content.contains("ActualText"), "{content}");
}

/// PDF/X writes one page, and says so when the document has artboards.
#[test]
fn pdf_x_says_artboards_share_one_page() {
    use photocraft_doc::{Artboard, Group};
    let mut d = doc(ColorMode::Rgb);
    let rect = Rect::new(0, 0, d.size.width as i32, d.size.height as i32);
    let group = Group { children: Vec::new(), expanded: true, artboard: Some(Artboard::new(rect)), frame_stroke: None };
    d.layers.push(Layer::new("Board", LayerContent::Group(group)));
    let out = save(&d, &x1a(None, 0.0), &Interrupt::NONE).unwrap();
    assert_eq!(lopdf::Document::load_mem(&out.bytes).unwrap().get_pages().len(), 1);
    assert!(out.warnings.iter().any(|w| w.contains("artboards")), "{:?}", out.warnings);
}
