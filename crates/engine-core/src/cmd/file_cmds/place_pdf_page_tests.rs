//! `file.placeEmbedded` and `file.placeLinked` take a `page` (#14109): a multi-page PDF places
//! that one page at its own size instead of every page side by side.

use super::*;

/// A PDF with one empty page per `(width, height)` in points.
fn pdf(pages: &[(u32, u32)]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let mut object = |out: &mut Vec<u8>, n: usize, body: String| {
        offsets.push((n, out.len()));
        out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
    };
    object(&mut out, 1, "<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + i)).collect();
    object(&mut out, 2, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
    for (i, (w, h)) in pages.iter().enumerate() {
        object(&mut out, 3 + i, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> >>"));
    }
    offsets.sort();
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for (_, at) in &offsets {
        out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4000, "height": 3000, "depth": 8})).unwrap();
    s
}

/// Width over height of the placed box.
fn aspect(r: &Value) -> f64 {
    let b: Vec<f64> = r["bounds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    (b[2] - b[0]) / (b[3] - b[1])
}

fn place_page(page: Option<Value>) -> Result<Value> {
    let mut s = session();
    let mut p = json!({"fit": false});
    if let Some(page) = page {
        p["page"] = page;
    }
    place_bytes(&mut s, "pres.pdf", pdf(&[(100, 60), (80, 80)]), None, &p)
}

#[test]
fn a_page_places_only_that_page_at_its_own_proportions() {
    let all = aspect(&place_page(None).unwrap());
    let first = aspect(&place_page(Some(json!(1))).unwrap());
    let second = aspect(&place_page(Some(json!(2))).unwrap());
    assert!(first > 1.0 && second < first, "page 1 is wider than page 2: {first} vs {second}");
    assert!((second - 1.0).abs() < 0.02, "page 2 is square: {second}");
    assert!(all > first, "both pages side by side are wider than page 1: {all} vs {first}");
}

#[test]
fn place_linked_takes_the_page_too() {
    let mut s = session();
    let r = place_bytes(&mut s, "pres.pdf", pdf(&[(100, 60), (80, 80)]), Some("pres.pdf".into()), &json!({"fit": false, "page": 2})).unwrap();
    assert!((aspect(&r) - 1.0).abs() < 0.02);
}

#[test]
fn a_page_the_pdf_does_not_have_or_not_a_page_number_is_an_error() {
    for page in [json!(3), json!(0), json!(-1), json!(1.5), json!("2"), json!(true), json!([2])] {
        let err = place_page(Some(page.clone())).expect_err(&format!("{page} is refused"));
        assert!(!err.to_string().is_empty());
    }
    // A refused page places nothing.
    let mut s = session();
    let before = s.active().unwrap().doc.layers.len();
    assert!(place_bytes(&mut s, "pres.pdf", pdf(&[(100, 60), (80, 80)]), None, &json!({"page": 9})).is_err());
    assert_eq!(s.active().unwrap().doc.layers.len(), before);
}

#[test]
fn a_file_that_is_not_a_pdf_ignores_the_page() {
    let mut s = session();
    let png = {
        let img = photocraft_codecs::Image::from_u8(20, 10, photocraft_codecs::ChannelLayout::Rgb, vec![200; 20 * 10 * 3]).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let r = place_bytes(&mut s, "one.png", png.clone(), None, &json!({"fit": false, "page": 2})).unwrap();
    assert!((aspect(&r) - 2.0).abs() < 0.05);
    // Not even a value a PDF would refuse stops it.
    for page in [json!(0), json!("x")] {
        let r = place_bytes(&mut s, "one.png", png.clone(), None, &json!({"fit": false, "page": page})).unwrap();
        assert!((aspect(&r) - 2.0).abs() < 0.05, "{page}");
    }
}

#[test]
fn a_placed_path_takes_the_page_once_the_job_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pres.pdf");
    std::fs::write(&path, pdf(&[(100, 60), (80, 80)])).unwrap();
    let path = path.to_string_lossy().into_owned();
    let mut s = session();
    let r = s.execute("file.placeEmbedded", json!({"path": path, "fit": false, "page": 2})).unwrap();
    assert!((aspect(&r) - 1.0).abs() < 0.02, "page 2 is square");
    let before = s.active().unwrap().doc.layers.len();
    assert!(s.execute("file.placeEmbedded", json!({"path": path, "page": 9})).is_err());
    assert_eq!(s.active().unwrap().doc.layers.len(), before, "a page the PDF does not have places nothing");
}
