//! #14141: Registration Marks add two star targets; Center Crop Marks get their cross bar.

use super::*;

/// Every inflated stream of a PDF, joined: the page content holds the marks.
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
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "marks", "background": "#ffffff"})).unwrap();
    s
}

/// The page content and the image box `[x, y, w, h]` of a dry-run print with `extra` params.
fn printed(s: &mut Session, extra: Value) -> (String, [f64; 4]) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("photocraft-marks-{}-{n}.pdf", std::process::id()));
    let mut p = json!({"output": path.to_string_lossy(), "dryRun": true, "paper": "a4"});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let result = s.execute("file.print", p).unwrap();
    let content = streams(&std::fs::read(&path).unwrap());
    let _ = std::fs::remove_file(path);
    let r = &result["imageRect"];
    (content, [0, 1, 2, 3].map(|i| r[i].as_f64().unwrap()))
}

/// The bounding box `[x0, y0, x1, y1]` of each filled star target (`q 0 g ... f Q`) on the printed
/// page, with the page's Emulsion Down mirror applied.
fn stars(content: &str, paper_w: f64, mirrored: bool) -> Vec<[f64; 4]> {
    let mut out = Vec::new();
    let mut lines = content.lines();
    while let Some(line) = lines.next() {
        if line != "q 0 g" {
            continue;
        }
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for l in lines.by_ref().take_while(|l| *l != "f") {
            let n: Vec<f64> = l.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            for p in n.chunks(2) {
                let x = if mirrored { paper_w - p[0] } else { p[0] };
                b = [b[0].min(x), b[1].min(p[1]), b[2].max(x), b[3].max(p[1])];
            }
        }
        out.push(b);
    }
    out
}

const A4_WIDTH: f64 = 595.0;

fn centre(b: [f64; 4]) -> (f64, f64) {
    ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
}

/// Whether the box `b` overlaps the image box `r`.
fn overlaps(b: [f64; 4], r: [f64; 4]) -> bool {
    b[0] < r[0] + r[2] && b[2] > r[0] && b[1] < r[1] + r[3] && b[3] > r[1]
}

#[test]
fn registration_marks_add_a_star_outside_the_top_left_and_bottom_right_corners() {
    let mut s = session();
    let (content, r) = printed(&mut s, json!({"registrationMarks": true}));
    let stars = stars(&content, A4_WIDTH, false);
    assert_eq!(stars.len(), 2);
    // PDF's y runs up: the top-left is left of the image and above it.
    let [first, second] = [centre(stars[0]), centre(stars[1])];
    let (top_left, bottom_right) = if first.1 > second.1 { (first, second) } else { (second, first) };
    assert!(top_left.0 < r[0] && top_left.1 > r[1] + r[3]);
    assert!(bottom_right.0 > r[0] + r[2] && bottom_right.1 < r[1]);
    assert!(stars.iter().all(|b| !overlaps(*b, r)), "no mark prints on the image");
}

#[test]
fn emulsion_down_moves_the_stars_to_the_top_right_and_bottom_left() {
    let mut s = session();
    let (content, r) = printed(&mut s, json!({"registrationMarks": true, "emulsionDown": true}));
    let mirrored_rect = [A4_WIDTH - r[0] - r[2], r[1], r[2], r[3]];
    let stars = stars(&content, A4_WIDTH, true);
    assert_eq!(stars.len(), 2);
    let [first, second] = [centre(stars[0]), centre(stars[1])];
    let (top, bottom) = if first.1 > second.1 { (first, second) } else { (second, first) };
    assert!(top.0 > mirrored_rect[0] + mirrored_rect[2] && top.1 > mirrored_rect[1] + mirrored_rect[3], "top-right");
    assert!(bottom.0 < mirrored_rect[0] && bottom.1 < mirrored_rect[1], "bottom-left");
}

#[test]
fn no_registration_marks_no_stars_and_the_other_marks_do_not_make_them() {
    let mut s = session();
    let (content, _) = printed(&mut s, json!({"cornerCropMarks": true, "centerCropMarks": true}));
    assert!(stars(&content, A4_WIDTH, false).is_empty());
}

#[test]
fn bullseyes_keep_their_place() {
    let mut s = session();
    let (content, r) = printed(&mut s, json!({"registrationMarks": true}));
    // The circle beside the middle of the top side starts at its right-most point.
    let (cx, cy) = (r[0] + r[2] / 2.0, r[1] + r[3] + MARK_GAP + MARK_LEN / 2.0);
    assert!(content.contains(&format!("{:.2} {cy:.2} m", cx + 5.0)), "{content}");
}

#[test]
fn center_crop_marks_are_crossed_by_a_line_parallel_to_their_side() {
    let mut s = session();
    let (content, r) = printed(&mut s, json!({"centerCropMarks": true}));
    let segments: Vec<[f64; 4]> = content
        .lines()
        .filter(|l| l.ends_with(" l S"))
        .map(|l| {
            let n: Vec<f64> = l.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            [n[0], n[1], n[2], n[3]]
        })
        .collect();
    let mx = r[0] + r[2] / 2.0;
    // Above the image: the short line points at it (vertical, at the middle); a horizontal line
    // through its middle crosses it, outside the image.
    let pointing = segments.iter().find(|s| s[0] == s[2] && (s[0] - mx).abs() < 0.01 && s[1] > r[1] + r[3] && s[3] > r[1] + r[3]).expect("the short line");
    let bar = segments.iter().find(|s| s[1] == s[3] && s[1] > r[1] + r[3] && s[0].min(s[2]) < mx && s[0].max(s[2]) > mx).expect("the cross bar");
    assert!(bar[1] > pointing[1].min(pointing[3]) && bar[1] < pointing[1].max(pointing[3]), "the bar crosses the line between its ends");
}

#[test]
fn native_windows_printing_draws_the_cross_bars_and_mirrors_the_stars() {
    let rect = (100.0, 200.0, 144.0, 72.0);
    let marks = Marks { corner_crop: false, center_crop: true, registration: true, bleed: 0.0 };
    let plain = windows_marks::cross_and_star_primitives(marks, rect, false);
    let mirrored = windows_marks::cross_and_star_primitives(marks, rect, true);
    let ellipses = |out: &[craft_print::rgb::Primitive]| -> Vec<(f64, f64)> {
        out.iter()
            .filter_map(|p| match p.shape {
                craft_print::rgb::Shape::Ellipse { bounds: (x, y, w, h) } => Some((x + w / 2.0, y + h / 2.0)),
                _ => None,
            })
            .collect()
    };
    // GDI's y runs down: top-left and bottom-right, then top-right and bottom-left.
    let [a, b] = ellipses(&plain)[..] else { panic!("two stars") };
    assert!(a.0 < rect.0 && a.1 < rect.1 && b.0 > rect.0 + rect.2 && b.1 > rect.1 + rect.3);
    let [a, b] = ellipses(&mirrored)[..] else { panic!("two stars") };
    assert!(a.0 > rect.0 + rect.2 && a.1 < rect.1 && b.0 < rect.0 && b.1 > rect.1 + rect.3);
    // The four cross bars are lines; nothing is drawn without the marks.
    assert!(plain.iter().filter(|p| p.width == 0.3 && matches!(p.shape, craft_print::rgb::Shape::Line { .. })).count() >= 4);
    assert!(windows_marks::cross_and_star_primitives(Marks::default(), rect, false).is_empty());
}

/// A wedge's arc midpoint lies on the rim like its two ends: the star's wedges do not reach past
/// the circle the GDI route draws.
#[test]
fn star_wedge_points_all_lie_on_the_rim() {
    let centre = (100.0, 200.0);
    let dist = |p: (f64, f64)| ((p.0 - centre.0).powi(2) + (p.1 - centre.1).powi(2)).sqrt();
    for [apex, a, mid, b] in star_wedges(centre) {
        assert!(dist(apex) < 1e-9);
        assert!((dist(mid) - dist(a)).abs() < 1e-9 && (dist(b) - dist(a)).abs() < 1e-9, "the arc midpoint is off the rim");
    }
}
