//! #29952: the page label printed without a window names the selected Background, as the document tab does.

use super::*;

/// Every inflated stream of a PDF, joined: the page content holds the label text.
fn streams(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while let Some(i) = pdf.get(at..).and_then(|rest| rest.windows(7).position(|w| w == b"stream\n")) {
        let start = at + i + 7;
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut flate2::read::ZlibDecoder::new(&pdf[start..]), &mut text);
        out.push_str(&text);
        at = start;
    }
    out
}

fn printed(s: &mut Session, tag: &str) -> String {
    let path = std::env::temp_dir().join(format!("photocraft-bglabel-{}-{tag}.pdf", std::process::id()));
    s.execute("file.print", json!({"output": path.to_string_lossy(), "dryRun": true, "paper": "a4", "labels": true})).unwrap();
    let content = streams(&std::fs::read(&path).unwrap());
    let _ = std::fs::remove_file(path);
    content
}

/// "oracle", saved, with the Background and a layer "Blue" above it.
fn session(with_layer: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "oracle", "background": "#ffffff"})).unwrap();
    if with_layer {
        s.execute("layer.new.layer", json!({"name": "Blue"})).unwrap();
    }
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    s
}

fn select_background(s: &mut Session) {
    let st = s.active_mut().unwrap();
    let bg = st.doc.layers.iter().find(|l| st.doc.is_background(l.id)).map(|l| l.id);
    assert!(bg.is_some());
    st.set_active_layer(bg);
}

#[test]
fn the_selected_background_is_named_when_the_document_has_other_layers() {
    let mut s = session(true);
    select_background(&mut s);
    let content = printed(&mut s, "named");
    assert!(content.contains(&format!("{} Tj", pdf_string("oracle (Background, RGB/8)"))), "{content}");
}

#[test]
fn a_lone_background_is_not_named() {
    let mut s = session(false);
    select_background(&mut s);
    let content = printed(&mut s, "lone");
    assert!(content.contains(&format!("{} Tj", pdf_string("oracle (RGB/8)"))), "{content}");
}

#[test]
fn another_active_layer_is_still_named() {
    let mut s = session(true);
    let content = printed(&mut s, "blue");
    assert!(content.contains(&format!("{} Tj", pdf_string("oracle (Blue, RGB/8)"))), "{content}");
}
