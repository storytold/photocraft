//! #14145: Functions › Background, the colour of the paper around the image.

use super::*;

/// Every inflated stream of a PDF, joined: the page content starts with the paper fill.
fn streams(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while let Some(i) = pdf[at..].windows(7).position(|w| w == b"stream\n") {
        let start = at + i + 7;
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut flate2::read::ZlibDecoder::new(&pdf[start..]), &mut text);
        out.push_str(&text);
        at = start;
    }
    out
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "paper", "background": "#ffffff"})).unwrap();
    s
}

fn printed(s: &mut Session, extra: Value) -> Vec<u8> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let private = tempfile::tempdir().unwrap();
    let path = private.path().join(format!("page{n}.pdf"));
    let mut p = json!({"output": path.to_string_lossy(), "dryRun": true, "paper": "a4"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("file.print", p).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(path);
    bytes
}

/// The first content line, the page fill.
fn fill(pdf: &[u8]) -> String {
    streams(pdf).lines().next().unwrap_or_default().to_string()
}

#[test]
fn white_background_is_the_page_as_it_was() {
    let mut s = session();
    let plain = printed(&mut s, json!({}));
    assert_eq!(plain, printed(&mut s, json!({"backgroundColor": "#ffffff"})));
    assert_eq!(plain, printed(&mut s, json!({"backgroundColor": "#FFFFFF"})));
    assert!(fill(&plain).starts_with("q 1 g "));
}

#[test]
fn another_colour_fills_the_page_with_it() {
    let mut s = session();
    let line = fill(&printed(&mut s, json!({"backgroundColor": "#ff8000"})));
    let n: Vec<f64> = line.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    assert!(line.contains(" rg ") && line.ends_with(" re f Q"), "{line}");
    // Red full, green about half, blue none; the fill covers the paper from its corner.
    assert!(n[0] > n[1] && n[1] > n[2], "{line}");
    assert_eq!(&n[3..5], &[0.0, 0.0]);
}

#[test]
fn a_malformed_background_is_an_error() {
    let mut s = session();
    for bad in [json!("red"), json!("#fff"), json!("#gggggg"), json!("ffffff"), json!(16777215), json!([1, 2, 3]), json!("#ffffff00")] {
        let p = json!({"dryRun": true, "send": false, "backgroundColor": bad.clone()});
        assert!(s.execute("file.print", p).is_err(), "{bad} is not a colour");
    }
}
