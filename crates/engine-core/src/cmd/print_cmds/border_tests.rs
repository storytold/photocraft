//! #14147: Functions › Border, a black frame of a set width at the image edge.

use super::*;

/// Every inflated stream of a PDF, joined: the page content holds the frame.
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
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "framed", "background": "#ffffff"})).unwrap();
    s
}

/// The PDF bytes and the job summary of a dry-run print with `extra` params.
fn printed(s: &mut Session, extra: Value) -> (Vec<u8>, Value) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("photocraft-border-{}-{n}.pdf", std::process::id()));
    let mut p = json!({"output": path.to_string_lossy(), "dryRun": true, "paper": "a4"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let result = s.execute("file.print", p).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(path);
    (bytes, result)
}

/// The numbers of the frame operator `q 0 G <width> w <x> <y> <w> <h> re S Q`, if the page has one.
fn frame(content: &str) -> Option<[f64; 5]> {
    let line = content.lines().find(|l| l.starts_with("q 0 G ") && l.ends_with(" re S Q"))?;
    let n: Vec<f64> = line.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    // `0` of the colour, then the width and the four numbers of the rectangle.
    Some([n[1], n[2], n[3], n[4], n[5]])
}

#[test]
fn no_border_leaves_the_page_byte_for_byte_as_it_was() {
    let mut s = session();
    let (plain, _) = printed(&mut s, json!({"cornerCropMarks": true}));
    let (zero, _) = printed(&mut s, json!({"cornerCropMarks": true, "border": 0}));
    assert_eq!(plain, zero);
    assert!(frame(&streams(&plain)).is_none());
}

#[test]
fn a_border_draws_a_black_frame_of_its_width_on_the_image_edge() {
    let mut s = session();
    let (plain, _) = printed(&mut s, json!({}));
    let (pdf, result) = printed(&mut s, json!({"border": 0.1}));
    let [width, x, y, w, h] = frame(&streams(&pdf)).expect("the page has a frame");
    let rect = &result["imageRect"];
    assert!((width - 0.1 * 72.0).abs() < 0.01, "the frame is as wide as the border");
    for (got, want) in [x, y, w, h].into_iter().zip(0..4) {
        assert!((got - rect[want].as_f64().unwrap()).abs() < 0.01, "the frame follows the image edge");
    }
    assert_ne!(pdf, plain);
}

#[test]
fn a_wider_border_draws_a_wider_frame() {
    let mut s = session();
    let width = |border: f64, s: &mut Session| frame(&streams(&printed(s, json!({"border": border})).0)).unwrap()[0];
    assert!(width(0.1, &mut s) > width(0.05, &mut s));
}

#[test]
fn a_bad_border_is_an_error() {
    let mut s = session();
    for bad in [json!(-0.01), json!("thick"), json!(true), json!([0.1]), json!(0.2), json!(1.0e9)] {
        let p = json!({"dryRun": true, "send": false, "border": bad.clone()});
        assert!(s.execute("file.print", p).is_err(), "{bad} is not a border");
    }
    // The widest border the dialog allows (0.150 in) is accepted.
    assert!(s.execute("file.print", json!({"dryRun": true, "send": false, "border": MAX_BORDER_INCHES})).is_ok());
}

#[test]
fn native_windows_printing_strokes_the_frame_around_the_image_box() {
    let rect = (100.0, 200.0, 144.0, 72.0);
    assert!(windows_marks::border_primitives(0.0, rect).is_empty());
    let frame = windows_marks::border_primitives(6.0, rect);
    assert_eq!(frame.len(), 4);
    assert!(frame.iter().all(|p| p.width == 6.0 && p.color == [0; 3]));
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in &frame {
        let craft_print::rgb::Shape::Line { from, to } = p.shape else { panic!("a frame is made of lines") };
        for (x, y) in [from, to] {
            (lo, hi) = ((lo.0.min(x), lo.1.min(y)), (hi.0.max(x), hi.1.max(y)));
        }
    }
    // The pen's round end caps reach half its width past each end: the drawn extent is the
    // image box grown by half the width, no further (the PDF frame's outer edge).
    let e = 3.0;
    assert_eq!(
        (lo.0 - e, lo.1 - e, hi.0 + e, hi.1 + e),
        (rect.0 - e, rect.1 - e, rect.0 + rect.2 + e, rect.1 + rect.3 + e),
        "caps do not bulge past the frame"
    );
    assert!(lo == (rect.0, rect.1) && hi == (rect.0 + rect.2, rect.1 + rect.3), "the strokes meet at the corners");
}

#[test]
fn scale_to_fit_keeps_the_whole_frame_inside_the_printable_area() {
    let mut s = session();
    let printable = [18.0, 18.0, 576.0, 756.0];
    for border in [0.0, 0.15] {
        let (_, result) = printed(&mut s, json!({"paper": "letter", "scaleToFit": true, "printable": printable, "border": border}));
        let r: Vec<f64> = (0..4).map(|i| result["imageRect"][i].as_f64().unwrap()).collect();
        let e = border * 72.0 / 2.0;
        assert!(r[0] - e >= printable[0] - 1e-6 && r[0] + r[2] + e <= printable[0] + printable[2] + 1e-6, "{border}: frame fits across: {r:?}");
        assert!(r[1] - e >= printable[1] - 1e-6 && r[1] + r[3] + e <= printable[1] + printable[3] + 1e-6, "{border}: frame fits down: {r:?}");
        if border == 0.0 {
            assert!((r[2] - printable[2]).abs() < 1e-6 || (r[3] - printable[3]).abs() < 1e-6, "no border keeps the old fit");
        }
    }
}
