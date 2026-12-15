//! #13403: paragraph text weighs its line breaks over the whole paragraph, as the reference
//! application's default composer does. Its PSDs are laid out that way, so a re-layout that filled
//! each line as far as it goes (entering edit mode re-lays out a PSD type layer) moved words
//! between lines: measured on a Photoshop-authored 240 px box, a word that still fitted at the end
//! of the second line was set at the start of the third, evening out the ragged edge.

use photocraft_doc::text::TextShape;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_engine::Session;
use serde_json::json;

const TEXT: &str = "Typography is the craft of arranging type to make written language legible, readable and appealing when displayed. Justification, hyphenation and leading shape the texture of a paragraph.";

fn text_layer(s: &Session, id: LayerId) -> TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not a type layer: {}", other.kind_name()),
    }
}

/// The advance of `text` set alone as point text in the layer's style (px), measured apart from
/// any line breaking.
fn measured(t: &TextLayer, text: &str) -> f32 {
    let mut point = t.clone();
    point.text = text.to_string();
    point.runs.iter_mut().for_each(|r| r.len = text.len());
    point.paragraphs.iter_mut().for_each(|p| p.len = text.len());
    point.shape = TextShape::Point;
    let l = photocraft_text::TextEngine::new().layout(&point, 72.0);
    l.lines.iter().map(|l| l.x1 - l.x0).fold(0.0, f32::max)
}

/// The box text's lines, as text with their trailing spaces.
fn raw_lines(s: &Session, id: LayerId) -> Vec<String> {
    let t = text_layer(s, id);
    let l = photocraft_text::TextEngine::new().layout(&t, 72.0);
    l.lines.iter().map(|line| t.text[line.range.clone()].to_string()).collect()
}

/// The box text's lines, as text.
fn lines(s: &Session, id: LayerId) -> Vec<String> {
    raw_lines(s, id).iter().map(|line| line.trim_end().to_string()).collect()
}

/// A session with a 72 ppi document open.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white", "resolution": 72})).unwrap();
    s
}

/// New 14 pt Inter box text `width` px wide.
fn box_text(s: &mut Session, text: &str, width: f32) -> LayerId {
    let made = s.execute("type.create", json!({"box": [8, 8, width, 280], "text": text, "size": 14, "font": "Inter"})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// Whether some line of `lines` (box text `width` px wide) leaves room for the word that starts
/// the next line.
fn moves_a_fitting_word_down(t: &TextLayer, lines: &[String], width: f32) -> bool {
    lines.windows(2).any(|pair| {
        let next = pair[1].split(' ').next().unwrap_or_default();
        measured(t, &format!("{} {next}", pair[0])) <= width
    })
}

/// The measured behaviour: every line fits the box and the words read in order, yet some line
/// leaves room for the word that starts the next one. Filling each line as far as it goes never
/// does.
#[test]
fn paragraph_text_moves_a_fitting_word_down_to_even_the_ragged_edge() {
    let mut s = session();
    let id = box_text(&mut s, TEXT, 260.0);
    let t = text_layer(&s, id);
    let TextShape::Box { width, .. } = t.shape else { panic!("type.create with a box made {:?}", t.shape) };
    let lines = lines(&s, id);
    assert!(lines.len() > 2, "{lines:?}");
    for line in &lines {
        assert!(measured(&t, line) <= width + 0.5, "{line:?} overflows the {width} px box: {lines:?}");
    }
    assert_eq!(lines.join(" "), TEXT, "the lines read the text in order");
    assert!(moves_a_fitting_word_down(&t, &lines, width), "no line moved a fitting word down; every line was filled as far as it goes: {lines:?}");
}

/// A colour change only paints: the words stay on the lines they had (a run split by style was
/// measured once per piece, which threw the planned breaks away).
#[test]
fn a_colour_change_inside_paragraph_text_keeps_its_line_breaks() {
    let mut s = session();
    let id = box_text(&mut s, TEXT, 260.0);
    let plain = lines(&s, id);
    let word = "written language";
    let at = TEXT.find(word).unwrap();
    s.execute("type.setStyle", json!({"layer": id.0, "range": [at, at + word.len()], "color": "#c0392b"})).unwrap();
    assert!(text_layer(&s, id).runs.len() > 1, "the colour has a run of its own");
    assert_eq!(lines(&s, id), plain, "the colour change moved words between lines");
}

/// Paragraph text with a tab fills each line as far as it goes: tab widths settle only after
/// the lines are broken, so its breaks aren't weighed together.
#[test]
fn paragraph_text_with_a_tab_fills_each_line() {
    let mut s = session();
    let id = box_text(&mut s, &format!("{TEXT}\t"), 260.0);
    let t = text_layer(&s, id);
    let TextShape::Box { width, .. } = t.shape else { panic!("type.create with a box made {:?}", t.shape) };
    let lines = lines(&s, id);
    assert!(lines.len() > 2, "{lines:?}");
    assert_eq!(lines.join(" "), TEXT, "the lines read the text in order");
    assert!(!moves_a_fitting_word_down(&t, &lines, width), "a paragraph with a tab weighed its breaks together: {lines:?}");
}

/// Text in a script that breaks between characters without spaces still breaks there when it has
/// some spaces: breaking only at the spaces would leave each line short.
#[test]
fn paragraph_text_with_ideographs_breaks_between_them() {
    const SEGMENT: &str = "文字組版行送設定";
    let mut s = session();
    let probe = box_text(&mut s, SEGMENT, 260.0);
    let segment = measured(&text_layer(&s, probe), SEGMENT);
    assert!(segment > 0.0, "the ideographs have no advance");
    // One segment fits a line, two don't: a line that breaks only at spaces holds one segment.
    let id = box_text(&mut s, &[SEGMENT; 4].join(" "), segment * 1.5);
    let lines = raw_lines(&s, id);
    let Some((_, broken)) = lines.split_last() else { panic!("no lines") };
    assert!(broken.len() > 1, "{lines:?}");
    assert!(broken.iter().any(|line| !line.ends_with(char::is_whitespace)), "every line broke at a space, none between ideographs: {lines:?}");
}

/// A paragraph set to the single-line composer (the file's `EveryLineComposer` false) keeps
/// filling each line as far as it goes, so no line leaves room for the next line's first word.
#[test]
fn single_line_composer_paragraph_fills_each_line() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white", "resolution": 72})).unwrap();
    let made = s.execute("type.create", json!({"box": [8, 8, 260, 280], "text": TEXT, "size": 14, "font": "Inter"})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    s.edit("Set the single-line composer", |doc, _| {
        let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a type layer") };
        t.paragraphs.iter_mut().for_each(|p| p.style.every_line_composer = false);
        Ok(())
    })
    .unwrap();
    let t = text_layer(&s, id);
    let TextShape::Box { width, .. } = t.shape else { panic!("not box text") };
    let lines = lines(&s, id);
    assert!(lines.len() > 2, "{lines:?}");
    assert_eq!(lines.join(" "), TEXT);
    let room = lines.windows(2).any(|pair| {
        let next = pair[1].split(' ').next().unwrap_or_default();
        measured(&t, &format!("{} {next}", pair[0])) <= width
    });
    assert!(!room, "a line left room for the next word: {lines:?}");
}
