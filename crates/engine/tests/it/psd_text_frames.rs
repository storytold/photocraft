//! What the edit commands leave in a saved PSD's text block (`Txt2`): a type layer's text object
//! names the frame it is drawn in there, so the frame has to follow the layer's box.

use std::sync::Arc;

use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_engine::Session;
use photocraft_text::engine_data::Value as E;
use photocraft_text::psd::parse_txt2;
use serde_json::json;

fn save(s: &Session) -> Vec<u8> {
    photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes
}

fn open(bytes: &[u8]) -> Document {
    photocraft_io::import("x.psd", bytes).unwrap().document
}

fn session(doc: Document) -> Session {
    let mut s = Session::new();
    s.add_document(doc, None);
    s
}

fn block(bytes: &[u8]) -> Vec<u8> {
    let doc = open(bytes);
    doc.metadata.psd_global_blocks.iter().find(|(_, key, _)| key == b"Txt2").map(|(_, _, d)| d.to_vec()).unwrap()
}

fn layer(s: &Session, text: &str) -> LayerId {
    let is = |c: &LayerContent| matches!(c, LayerContent::Text(t) if t.text == text);
    s.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l).find(|l| is(&l.content)).unwrap().id
}

/// The kind (0 point type, 1 box) and size of the frame the object with `text` is drawn in.
fn frame(txt2: &[u8], text: &str) -> (i64, f64, f64) {
    let block = parse_txt2(txt2).unwrap();
    let list = |path: [&str; 2]| block.path(&path).and_then(E::as_array).unwrap();
    let is = |o: &&E| o.path(&["0", "0"]).and_then(E::as_str).is_some_and(|t| t.trim_end_matches('\r') == text);
    let object = list(["1", "1"]).iter().find(is).unwrap();
    let number = object.path(&["1", "0"]).and_then(E::as_array).unwrap()[0].get("0").and_then(E::as_i64).unwrap();
    let frame = &block.path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[usize::try_from(number).unwrap()];
    let points: Vec<f64> = frame.path(&["0", "1", "0"]).and_then(E::as_array).unwrap_or(&[]).iter().filter_map(E::as_f64).collect();
    let extent = |from: usize| {
        let all = points.iter().skip(from).step_by(2);
        all.clone().copied().reduce(f64::max).unwrap_or(0.0) - all.copied().reduce(f64::min).unwrap_or(0.0)
    };
    (frame.path(&["0", "2", "0"]).and_then(E::as_i64).unwrap_or(0), extent(0), extent(1))
}

/// A frame with a matrix.
const MATRIX: &str = "<< /0 << /2 << /2 [ 1.0 0.0 0.0 1.0 5.0 6.0 ] >> >> >>";

/// A block as another program writes it, made by hand: one text "AV", drawn in `frame`.
fn foreign_block(frame: &str) -> Vec<u8> {
    let wide = |s: &str| -> String { std::iter::once("\u{fe}\u{ff}".to_string()).chain(s.chars().map(|c| format!("\0{c}"))).collect() };
    let (none, text, font) = (wide(""), wide("AV\r"), wide("MyriadPro-Regular"));
    let object = format!(
        "<< /0 << /0 ({text}) /5 << /0 [ << /0 << /0 << /0 ({none}) /5 << /7 1.2 >> /6 1 >> >> /1 3 >> ] >> /6 << /0 [ << /0 << /0 << /0 ({none}) /6 << /0 0 /1 12.0 /11 1 /53 << /99 /SimplePaint /0 << /0 1 /1 [ 1.0 0.0 0.0 0.0 ] >> >> >> >> >> /1 3 >> ] >> >> /1 << /0 [ << /0 0 >> ] >> >>"
    );
    let resources = format!(
        "/1 << /0 [ << /0 << /99 /CoolTypeFont /0 << /0 ({font}) /2 1 >> >> >> ] >> /5 << /0 [ << /0 << /0 ({none}) >> >> ] >> /6 << /0 [ << /0 << /0 ({none}) >> >> ] >> /8 << /0 [ {frame} ] >>"
    );
    let text = format!("\n\n/98 << /0 14 >> /0 << {resources} >> /1 << /0 << /2 0 >> /1 [ {object} ] >>");
    text.chars().map(|c| c as u32 as u8).collect()
}

/// A file with the line "AV" and, unless `None`, `txt2` for its text block, opened.
fn opened(txt2: Option<Vec<u8>>) -> Session {
    opened_with(json!({"x": 10, "y": 40, "text": "AV", "kerning": "optical"}), txt2)
}

/// [`opened`] with the type layer `type.create` makes of `text`.
fn opened_with(text: serde_json::Value, txt2: Option<Vec<u8>>) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    s.execute("type.create", text).unwrap();
    let mut doc = open(&save(&s));
    if let Some(txt2) = txt2 {
        doc.metadata.psd_global_blocks.retain(|(_, key, _)| key != b"Txt2");
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"Txt2", Arc::new(txt2)));
    }
    session(doc)
}

/// A text box added here follows each resize after the file was reopened, and its undo; point type
/// gets a box when it becomes paragraph type, and loses it on the way back. In another program's
/// file as in our own, where the other program's own frame stays.
#[test]
fn a_frame_follows_the_box_through_the_edit_commands() {
    for (name, txt2) in [("own", None), ("foreign", Some(foreign_block(MATRIX)))] {
        let mut s = opened(txt2.clone());
        s.execute("type.create", json!({"text": "a box", "box": [20, 60, 100, 40]})).unwrap();
        s.execute("type.create", json!({"x": 20, "y": 150, "text": "a line"})).unwrap();
        let saved = save(&s);
        assert_eq!((frame(&block(&saved), "a box"), frame(&block(&saved), "a line")), ((1, 100.0, 40.0), (0, 0.0, 0.0)), "{name}");

        let mut s = session(open(&saved));
        assert!(block(&save(&s)) == block(&saved), "{name}: unedited");
        let id = layer(&s, "a box").0;
        for (width, height) in [(140, 50), (80, 45)] {
            s.execute("type.edit", json!({"layer": id, "box": [20, 60, width, height]})).unwrap();
            assert_eq!(frame(&block(&save(&s)), "a box"), (1, f64::from(width), f64::from(height)), "{name}");
        }
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(frame(&block(&save(&s)), "a box"), (1, 140.0, 50.0), "{name}: one undo");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(block(&save(&s)) == block(&saved), "{name}: all undone");

        let id = layer(&s, "a line").0;
        s.execute("type.convertToParagraphText", json!({"layer": id})).unwrap();
        let text = save(&s);
        let (kind, width, height) = frame(&block(&text), "a line");
        assert!(kind == 1 && width > 10.0 && height > 5.0, "{name}: {kind} {width} {height}");
        let mut s = session(open(&text));
        assert!(block(&save(&s)) == block(&text), "{name}: unedited paragraph type");
        let id = layer(&s, "a line").0;
        s.execute("type.convertToPointText", json!({"layer": id})).unwrap();
        assert_eq!(frame(&block(&save(&s)), "a line"), (0, 0.0, 0.0), "{name}");

        if let Some(txt2) = txt2 {
            let id = layer(&s, "AV").0;
            s.execute("type.edit", json!({"layer": id, "box": [10, 20, 90, 40]})).unwrap();
            let first = |d: &[u8]| parse_txt2(d).unwrap().path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[0].clone();
            assert_eq!(first(&block(&save(&s))), first(&txt2), "a frame with a matrix");
        }
    }
}

/// The file's own frame of a text box follows the box when it is a plain rectangle. Text that runs
/// inside another shape keeps that shape through every edit: the layer's box doesn't tell it.
#[test]
fn a_files_own_box_frame_follows_only_as_a_rectangle() {
    let rectangle = "10.0 20.0 10.0 20.0 60.0 20.0 60.0 20.0 60.0 20.0 60.0 20.0 60.0 50.0 60.0 50.0 60.0 50.0 60.0 50.0 10.0 50.0 10.0 50.0 10.0 50.0 10.0 50.0 10.0 20.0 10.0 20.0";
    // The top side bulges, inside the same extent.
    let curved = rectangle.replacen("10.0 20.0 10.0 20.0 60.0 20.0", "10.0 20.0 30.0 35.0 60.0 20.0", 1);
    let first = |s: &Session| parse_txt2(&block(&save(s))).unwrap().path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[0].clone();
    for (points, follows) in [(rectangle, true), (&curved, false)] {
        let own = format!("<< /0 << /1 << /0 [ {points} ] >> /2 << /0 1 /6 [ -2.0 -2.0 ] /11 << /4 -2 /18 -2.0 /22 0.025 >> >> >> >>");
        let mut s = opened_with(json!({"box": [10, 20, 50, 30], "text": "AV", "kerning": "optical"}), Some(foreign_block(&own)));
        let before = first(&s);
        assert_eq!(before, parse_txt2(&foreign_block(&own)).unwrap().path(&["0", "8", "0"]).and_then(E::as_array).unwrap()[0], "unedited");
        let id = layer(&s, "AV").0;
        s.execute("type.edit", json!({"layer": id, "box": [10, 20, 90, 40]})).unwrap();
        let resized = first(&s);
        assert_eq!(resized != before, follows, "{resized:?}");
        if follows {
            assert_eq!(frame(&block(&save(&s)), "AV"), (1, 90.0, 40.0));
        }
        // A letter changed after the file was reopened.
        let mut s = session(open(&save(&s)));
        let id = layer(&s, "AV").0;
        s.execute("type.edit", json!({"layer": id, "text": "AW"})).unwrap();
        assert_eq!(first(&s), resized);
    }
}
