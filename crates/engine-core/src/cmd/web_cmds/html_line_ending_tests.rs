//! #28226: the page of Save for Web has the line ends of the platform it is written on.

use photocraft_geom::Rect;
use serde_json::json;

use super::save_web::html_table_with;
use super::*;

/// The line breaks of `text`: those that are CRLF, and all of them.
fn breaks(text: &str) -> (usize, usize) {
    (text.matches("\r\n").count(), text.matches('\n').count())
}

#[test]
fn an_exported_page_has_the_line_ends_of_this_platform_and_keeps_those_of_a_slices_text() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150, "background": "#336699"})).unwrap();
    s.execute("slice.new", json!({"rect": [50, 25, 100, 100], "url": "https://example.org", "target": "a\r\nb", "alt": "c\r\nd\ne"})).unwrap();
    s.execute("slice.new", json!({"rect": [0, 0, 40, 20], "kind": "noImage", "cellText": "one\r\ntwo\nthree"})).unwrap();
    let mut page = String::new();
    save_for_web_with_writer(&mut s, &json!({"format": "gif", "dir": "out", "html": true}), &mut |path, bytes| {
        if path.ends_with(".html") {
            page = String::from_utf8(bytes.to_vec()).unwrap();
        }
        Ok(())
    })
    .unwrap();
    let texts = [">one\r\ntwo\nthree</td>", " target=\"a\r\nb\"", " alt=\"c\r\nd\ne\""];
    assert!(texts.iter().all(|text| page.contains(text)), "{page}");
    let (crlf, all) = breaks(&texts.iter().fold(page.clone(), |page, text| page.replace(text, "")));
    assert!(all > 20 && crlf == if cfg!(windows) { all } else { 0 }, "{crlf} of {all}: {page}");
}

#[test]
fn both_line_ends_give_the_same_page() {
    let page = |eol: &str| {
        let cell = |rect: Rect| (rect, String::new(), format!("{eol}\t\t\t<img src=\"a.gif\">"));
        html_table_with(eol, "web", (20, 10), &[cell(Rect::new(0, 0, 10, 10)), cell(Rect::new(10, 0, 20, 10))], Some("spacer.gif"))
    };
    let (unix, windows) = (page("\n"), page("\r\n"));
    assert!(!unix.contains('\r'));
    assert_eq!(windows, unix.replace('\n', "\r\n"));
}
