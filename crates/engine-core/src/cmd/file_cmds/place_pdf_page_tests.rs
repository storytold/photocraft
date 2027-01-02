//! `file.placeEmbedded` takes a `page` (#14109): a multi-page PDF places that one page at its own
//! size instead of every page side by side, and the smart object keeps showing that page (#13136).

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

/// #13136: a linked smart object renders its file again with every page, so Place Linked can't
/// keep one page of a PDF and refuses `page`, placing nothing. Without `page` it places as before.
#[test]
fn place_linked_refuses_a_pdf_page() {
    let mut s = session();
    let before = s.active().unwrap().doc.layers.len();
    let refused = place_bytes(&mut s, "pres.pdf", pdf(&[(100, 60), (80, 80)]), Some("pres.pdf".into()), &json!({"fit": false, "page": 2}));
    assert!(refused.is_err(), "a linked PDF can't keep one page");
    assert_eq!(s.active().unwrap().doc.layers.len(), before, "a refused place adds no layer");
    assert!(place_bytes(&mut s, "pres.pdf", pdf(&[(100, 60), (80, 80)]), Some("pres.pdf".into()), &json!({"fit": false})).is_ok());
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

/// A PDF with one page per `(width, height)` in points, each painted black all over, so a render
/// of it has pixels where the page is.
fn painted_pdf(pages: &[(u32, u32)]) -> Vec<u8> {
    pdf_with_content(pages, |w, h| format!("0 0 0 rg 0 0 {w} {h} re f"))
}

fn pdf_with_content(pages: &[(u32, u32)], content: impl Fn(u32, u32) -> String) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let mut object = |out: &mut Vec<u8>, n: usize, body: String| {
        offsets.push((n, out.len()));
        out.extend_from_slice(format!("{n} 0 obj\n{body}\nendobj\n").as_bytes());
    };
    let n = pages.len();
    object(&mut out, 1, "<< /Type /Catalog /Pages 2 0 R >>".into());
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
    object(&mut out, 2, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
    for (i, (w, h)) in pages.iter().enumerate() {
        object(&mut out, 3 + i, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << >> /Contents {} 0 R >>", 3 + n + i));
    }
    for (i, (w, h)) in pages.iter().enumerate() {
        let paint = content(*w, *h);
        object(&mut out, 3 + n + i, format!("<< /Length {} >>\nstream\n{paint}\nendstream", paint.len()));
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

#[test]
fn placing_a_scan_keeps_the_page_margins() {
    // A square inline image on a landscape page.
    let bytes = pdf_with_content(&[(72, 36)], |_, _| "q 18 0 0 18 9 9 cm BI /W 1 /H 1 /CS /G /BPC 8 ID x EI Q".into());
    let mut s = session();
    let r = place_bytes(&mut s, "scan.pdf", bytes, None, &json!({"fit": false})).unwrap();
    assert!((aspect(&r) - 2.0).abs() < 0.02, "place the whole page, not just the square image");
}

/// Width over height of what the smart object `layer` (from a place's result) shows when it is
/// rendered again from its contents, as a transform or a frame renders it.
fn rendered_aspect(s: &Session, layer: &Value) -> f64 {
    let id = photocraft_doc::LayerId(layer.as_u64().unwrap());
    let b = crate::smart_cmds::object_bounds(&s.active().unwrap().doc, id).expect("the smart object renders from its contents");
    f64::from(b.x1 - b.x0) / f64::from(b.y1 - b.y0)
}

/// #13136: a page placed as an embedded smart object keeps showing only that page when it is
/// rendered again from its contents (after a transform, for instance), instead of every page of
/// the PDF squeezed into the page's box.
#[test]
fn a_placed_page_renders_again_as_that_page_alone() {
    let mut s = session();
    let r = place_bytes(&mut s, "pres.pdf", painted_pdf(&[(100, 60), (80, 80)]), None, &json!({"fit": false, "page": 2})).unwrap();
    assert!((aspect(&r) - 1.0).abs() < 0.02, "page 2 is square");
    let again = rendered_aspect(&s, &r["layer"]);
    assert!((again - 1.0).abs() < 0.05, "rendered again it is still square page 2, not both pages side by side: {again}");
    // Without `page` the object holds the whole file and renders every page, as before.
    let all = place_bytes(&mut s, "pres.pdf", painted_pdf(&[(100, 60), (80, 80)]), None, &json!({"fit": false})).unwrap();
    assert!(rendered_aspect(&s, &all["layer"]) > again + 0.5, "both pages side by side are wider than one");
}

/// #13136: Edit Contents of a placed page opens that page alone, not the whole PDF.
#[test]
fn edit_contents_of_a_placed_page_opens_that_page() {
    let mut s = session();
    let r = place_bytes(&mut s, "pres.pdf", painted_pdf(&[(100, 60), (80, 80)]), None, &json!({"fit": false, "page": 1})).unwrap();
    let docs = s.documents().len();
    let layer = r["layer"].clone();
    s.execute("layer.smartObjects.editContents", json!({"layer": layer})).unwrap();
    assert_eq!(s.documents().len(), docs + 1, "the contents open as a document");
    let size = s.active().unwrap().doc.size;
    let wide = f64::from(size.width) / f64::from(size.height);
    // Page 1 is 100 x 60 pt; both pages side by side would be far wider.
    assert!((wide - 100.0 / 60.0).abs() < 0.05, "the contents are page 1 alone: {}x{}", size.width, size.height);
}

/// #13136: a page placed with `page` is what was asked for, so the importer's note that it read
/// only some of the PDF's pages is no warning; a place without `page` that reads part of the PDF
/// (Preferences › File Handling's page range) still warns.
#[test]
fn a_placed_page_does_not_warn_that_other_pages_were_left_out() {
    let warns = |r: &Value| r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("imported pages"));
    for page in [1, 2] {
        let r = place_page(Some(json!(page))).unwrap();
        assert!(!warns(&r), "page {page}: {}", r["warnings"]);
    }
    let mut s = session();
    s.edit_prefs(|p| (p.file_handling.pdf_first_page, p.file_handling.pdf_last_page) = (2, 2));
    let r = place_bytes(&mut s, "pres.pdf", pdf(&[(100, 60), (80, 80)]), None, &json!({"fit": false})).unwrap();
    assert!(warns(&r), "a page range without `page` still says what was left out: {}", r["warnings"]);
}

/// A `.pdf` whose header does not start the file (a line before `%PDF-`) is still read by the PDF
/// importer, so `page` places that page of it, and Place Linked refuses `page` for it. Content
/// with a raster signature named `.pdf` is not a PDF and ignores `page`.
#[test]
fn a_page_of_a_pdf_whose_header_is_not_first_places_that_page() {
    let mut late = b"\n".to_vec();
    late.extend(pdf(&[(100, 60), (80, 80)]));
    let mut s = session();
    let r = place_bytes(&mut s, "pres.pdf", late.clone(), None, &json!({"fit": false, "page": 2})).unwrap();
    assert!((aspect(&r) - 1.0).abs() < 0.02, "page 2 is square: {}", aspect(&r));
    let before = s.active().unwrap().doc.layers.len();
    assert!(place_bytes(&mut s, "pres.pdf", late, Some("pres.pdf".into()), &json!({"fit": false, "page": 2})).is_err(), "a linked PDF can't keep one page");
    assert_eq!(s.active().unwrap().doc.layers.len(), before);
    let png = {
        let img = photocraft_codecs::Image::from_u8(20, 10, photocraft_codecs::ChannelLayout::Rgb, vec![200; 20 * 10 * 3]).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    };
    let r = place_bytes(&mut s, "image.pdf", png, None, &json!({"fit": false, "page": 2})).unwrap();
    assert!((aspect(&r) - 2.0).abs() < 0.05, "PNG contents named .pdf place as the image");
}
