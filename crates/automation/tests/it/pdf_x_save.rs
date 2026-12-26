//! `doc.save` writes the PDF/X its params ask for, and keeps a profile file outside the granted
//! folders out of the PDF.

use photocraft_automation::{AuthorizedWorkspace, Headless};
use serde_json::{Value, json};

fn saved(headless: &mut Headless, path: &std::path::Path, extra: Value) -> Result<Vec<u8>, String> {
    let mut params = json!({"path": path.to_str().unwrap()});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    headless.handle("doc.save", params).map_err(|e| format!("{e:?}"))?;
    Ok(std::fs::read(path).unwrap())
}

fn has(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Without a `path` the document's own file is written: a print standard is refused there, not
/// dropped, and the file stays as it was.
#[test]
fn doc_save_without_a_path_refuses_a_print_standard() {
    let work = tempfile::tempdir().unwrap();
    let psd = work.path().join("own.psd");
    let mut headless = Headless::trusted_local();
    headless.handle("doc.new", json!({"width": 8, "height": 8})).unwrap();
    saved(&mut headless, &psd, json!({})).unwrap();
    std::fs::write(&psd, b"unchanged").unwrap();
    let e = headless.handle("doc.save", json!({"pdfStandard": "x3-2002", "pdfOutputProfile": "working-cmyk"})).unwrap_err();
    assert!(format!("{e:?}").contains("PDF/X-3"), "{e:?}");
    assert_eq!(std::fs::read(&psd).unwrap(), b"unchanged");
    headless.handle("doc.save", json!({"pdfStandard": "none"})).unwrap();
    assert_ne!(std::fs::read(&psd).unwrap(), b"unchanged");
}

#[test]
fn doc_save_writes_pdf_x_and_reads_no_ungranted_profile_file() {
    let outside = tempfile::tempdir().unwrap();
    let profile = outside.path().join("printer.icc");
    std::fs::write(&profile, craft_cms::Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    let work = tempfile::tempdir().unwrap();
    let granted_profile = work.path().join("printer.icc");
    std::fs::copy(&profile, &granted_profile).unwrap();
    let granted = AuthorizedWorkspace::with_read_roots([work.path()], Some(work.path())).unwrap();
    let by_file = json!({"pdfStandard": "x4-2008", "pdfOutputProfile": profile.to_str().unwrap()});
    for (mut headless, trusted) in [(Headless::trusted_local(), true), (Headless::with_workspace(granted), false)] {
        headless.handle("doc.new", json!({"width": 8, "height": 8})).unwrap();
        let pdf = work.path().join(format!("{trusted}.pdf"));
        assert!(!has(&saved(&mut headless, &pdf, json!({})).unwrap(), "GTS_PDFX"));
        assert!(has(&saved(&mut headless, &pdf, json!({"pdfStandard": "x4-2008", "pdfOutputProfile": "working-cmyk"})).unwrap(), "GTS_PDFX"));
        assert_eq!(saved(&mut headless, &pdf, by_file.clone()).is_ok(), trusted, "a profile file outside the granted folders");
        let inside = json!({"pdfStandard": "x4-2008", "pdfOutputProfile": granted_profile.to_str().unwrap()});
        assert!(has(&saved(&mut headless, &pdf, inside).unwrap(), "GTS_PDFX"), "a profile file in the granted folder");
        assert!(saved(&mut headless, &pdf, json!({"pdfBleedMm": 3})).is_err(), "a bleed without a standard");
        // Only a PDF reads the output profile, whether the name or `format` makes it one.
        let unknown = json!({"pdfStandard": "x4-2008", "pdfOutputProfile": "no-such-profile"});
        assert!(saved(&mut headless, &work.path().join(format!("{trusted}.png")), unknown.clone()).is_ok(), "a PNG");
        assert!(saved(&mut headless, &work.path().join(format!("{trusted}-bleed.png")), json!({"pdfBleedMm": 3})).is_ok(), "a PNG with a PDF's bleed");
        assert!(saved(&mut headless, &pdf, unknown.clone()).is_err(), "a PDF");
        for format in ["pdf", ".pdf", "report.pdf", "print/pdf", "print\\pdf"] {
            let mut by_format = unknown.clone();
            by_format["format"] = format.into();
            assert!(saved(&mut headless, &work.path().join(format!("{trusted}.out")), by_format).is_err(), "a PDF by `format` {format}");
        }
    }
}
