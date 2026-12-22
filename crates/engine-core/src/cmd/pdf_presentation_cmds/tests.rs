use super::*;

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-pdf-presentation-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.to_string_lossy().into_owned()
}

/// Writes a small PNG (`w`×`h`, grey level `v`) at `path` and returns it.
fn png(path: &str, w: u32, h: u32, v: u8) -> String {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": format!("#{v:02x}{v:02x}{v:02x}")})).unwrap();
    crate::file_cmds::save_doc(&s.active().unwrap().doc, path, None).unwrap();
    path.to_string()
}

fn count_occurrences(bytes: &[u8], needle: &str) -> usize {
    String::from_utf8_lossy(bytes).matches(needle).count()
}

#[test]
fn two_images_merge_into_one_two_page_pdf() {
    let dir = tmp("basic");
    let a = png(&format!("{dir}/a.png"), 20, 10, 40);
    let b = png(&format!("{dir}/b.png"), 12, 18, 200);
    let out = format!("{dir}/out.pdf");
    let mut s = crate::session();
    let r = s.execute("file.automate.pdfPresentation", json!({"input": [a, b], "path": out})).unwrap();
    assert_eq!(r["pages"], 2);
    assert_eq!(r["inputs"], 2);
    let pdf = std::fs::read(&out).unwrap();
    assert!(pdf.starts_with(b"%PDF-"), "a PDF file");
    assert_eq!(count_occurrences(&pdf, "/Type /Page "), 2, "two page objects");
    assert_eq!(count_occurrences(&pdf, "/DCTDecode"), 2, "JPEG pages by default");
    // The pages print at the images' resolution: 20x10 and 12x18 px at 96 dpi (the default).
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/MediaBox [0 0 20.000 10.000]"), "20x10 px at the default 72 dpi prints 20x10 pt: {text}");
    assert!(text.contains("/MediaBox [0 0 12.000 18.000]"), "the second page keeps its own size: {text}");
}

#[test]
fn zip_encoding_writes_flate_pages() {
    let dir = tmp("zip");
    let a = png(&format!("{dir}/a.png"), 8, 8, 90);
    let out = format!("{dir}/out.pdf");
    let mut s = crate::session();
    s.execute("file.automate.pdfPresentation", json!({"input": [a], "path": out, "encoding": "zip"})).unwrap();
    let pdf = std::fs::read(&out).unwrap();
    assert_eq!(count_occurrences(&pdf, "/FlateDecode"), 1);
    assert_eq!(count_occurrences(&pdf, "/DCTDecode"), 0, "zip needs no JPEG");
}

#[test]
fn a_pdf_input_contributes_each_of_its_pages() {
    let dir = tmp("pdfin");
    let a = png(&format!("{dir}/a.png"), 10, 10, 30);
    let b = png(&format!("{dir}/b.png"), 10, 10, 220);
    let first = format!("{dir}/first.pdf");
    let mut s = crate::session();
    s.execute("file.automate.pdfPresentation", json!({"input": [a.clone(), b.clone()], "path": first})).unwrap();
    // Merge the two-page PDF with a third image: 2 + 1 pages.
    let c = png(&format!("{dir}/c.png"), 10, 10, 120);
    let out = format!("{dir}/out.pdf");
    let r = s.execute("file.automate.pdfPresentation", json!({"input": [first, c], "path": out})).unwrap();
    assert_eq!(r["pages"], 3);
    let pdf = std::fs::read(&out).unwrap();
    assert_eq!(count_occurrences(&pdf, "/Type /Page "), 3);
}

#[test]
fn an_open_document_merges_its_current_state() {
    let dir = tmp("opendoc");
    let a = png(&format!("{dir}/a.png"), 10, 10, 30);
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 14, "height": 14, "background": "#102030"})).unwrap();
    let id = s.active().unwrap().doc.id.0;
    let out = format!("{dir}/out.pdf");
    let r = s.execute("file.automate.pdfPresentation", json!({"input": [{"document": id}, a], "path": out})).unwrap();
    assert_eq!(r["pages"], 2);
    let pdf = std::fs::read(&out).unwrap();
    assert_eq!(count_occurrences(&pdf, "/Type /Page "), 2);
    // The document was never saved: only its in-memory id could produce the first page.
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/MediaBox [0 0 14.000 14.000]"), "14 px at the default 72 dpi: {text}");
}

#[test]
fn a_missing_input_fails_the_merge_and_writes_nothing() {
    let dir = tmp("strict");
    let a = png(&format!("{dir}/a.png"), 10, 10, 30);
    let out = format!("{dir}/out.pdf");
    let mut s = crate::session();
    let r = s.execute("file.automate.pdfPresentation", json!({"input": [a, format!("{dir}/missing.png")], "path": out}));
    assert!(r.is_err(), "strict: any unreadable input fails the merge");
    assert!(!std::path::Path::new(&out).exists(), "nothing is written");
}

#[test]
fn bad_params_are_errors_not_panics() {
    let dir = tmp("params");
    let mut s = crate::session();
    for p in [
        json!({}),
        json!({"input": [], "path": format!("{dir}/x.pdf")}),
        json!({"input": [1, null], "path": format!("{dir}/x.pdf")}),
        json!({"input": [{"wrong": 3}], "path": format!("{dir}/x.pdf")}),
    ] {
        assert!(s.execute("file.automate.pdfPresentation", p).is_err());
    }
}

#[test]
fn page_order_follows_the_input_order() {
    let dir = tmp("order");
    // 30x10 first, 10x30 second: the MediaBoxes must appear in that order in the file.
    let wide = png(&format!("{dir}/wide.png"), 30, 10, 40);
    let tall = png(&format!("{dir}/tall.png"), 10, 30, 200);
    let out = format!("{dir}/out.pdf");
    let mut s = crate::session();
    s.execute("file.automate.pdfPresentation", json!({"input": [wide, tall], "path": out})).unwrap();
    let pdf = std::fs::read(&out).unwrap();
    let text = String::from_utf8_lossy(&pdf);
    let wide_at = text.find("/MediaBox [0 0 30.000 10.000]").expect("wide page");
    let tall_at = text.find("/MediaBox [0 0 10.000 30.000]").expect("tall page");
    assert!(wide_at < tall_at, "the wide page leads: {text}");
}

#[test]
fn the_page_budget_is_enforced_across_inputs() {
    // 1001 one-page inputs: the budget check runs before every source, so the merge fails
    // strictly instead of writing page 1001 — or underflowing the remaining-pages count of a
    // later PDF input.
    let dir = tmp("budget");
    let a = png(&format!("{dir}/a.png"), 4, 4, 120);
    let inputs: Vec<String> = (0..1001).map(|_| a.clone()).collect();
    let out = format!("{dir}/out.pdf");
    let mut s = crate::session();
    let r = s.execute("file.automate.pdfPresentation", json!({"input": inputs, "path": out}));
    assert!(r.is_err(), "1001 pages exceed the 1000-page limit of one merged PDF");
    assert!(!std::path::Path::new(&out).exists(), "a failed merge writes nothing");
}

#[test]
fn the_payload_budget_bounds_the_write_peak() {
    // raster_pdf clones every payload and copies them into the output buffer, so the write
    // peaks at about three times the compressed bytes held: the aggregate is refused a page
    // before that peak passes the engine's dense-buffer allowance.
    let max = crate::allocation::MAX_DENSE_BYTES / 3;
    assert!(!over_payload_budget(max), "at the budget the write still fits the allowance");
    assert!(over_payload_budget(max + 1), "one page past it fails the merge strictly");
    assert!(over_payload_budget(u64::MAX), "huge inputs saturate instead of wrapping small");
}
