//! #13403: paragraph text set to the every-line composer weighs its line breaks over the whole
//! paragraph, as the reference application's does. Its PSDs that use it are laid out that way, so a re-layout that filled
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

/// New 14 pt Inter box text `width` px wide, as `type.create` makes it.
fn new_box_text(s: &mut Session, text: &str, width: f32) -> LayerId {
    let made = s.execute("type.create", json!({"box": [8, 8, width, 280], "text": text, "size": 14, "font": "Inter"})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// New 14 pt Inter box text `width` px wide, set to the every-line composer.
fn box_text(s: &mut Session, text: &str, width: f32) -> LayerId {
    let id = new_box_text(s, text, width);
    set_composer(s, id, true);
    id
}

/// The laid-out width of each of the layer's lines (px), spaces tightened or stretched included.
fn line_widths(t: &TextLayer) -> Vec<f32> {
    photocraft_text::TextEngine::new().layout(t, 72.0).lines.iter().map(|l| l.x1 - l.x0).collect()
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
    for (line, w) in lines.iter().zip(line_widths(&t)) {
        assert!(w <= width + 0.5, "{line:?} ({w} px) overflows the {width} px box: {lines:?}");
    }
    assert_eq!(lines.join(" "), TEXT, "the lines read the text in order");
    assert!(moves_a_fitting_word_down(&t, &lines, width), "no line moved a fitting word down; every line was filled as far as it goes: {lines:?}");
}

/// New paragraph text takes the reference application's default, the single-line composer: each
/// line is filled as far as it goes.
#[test]
fn new_paragraph_text_fills_each_line() {
    let mut s = session();
    let id = new_box_text(&mut s, TEXT, 260.0);
    let t = text_layer(&s, id);
    let TextShape::Box { width, .. } = t.shape else { panic!("type.create with a box made {:?}", t.shape) };
    assert!(t.paragraph_runs().iter().all(|p| !p.style.every_line_composer), "new text took the every-line composer");
    let lines = lines(&s, id);
    assert!(lines.len() > 2, "{lines:?}");
    assert!(!moves_a_fitting_word_down(&t, &lines, width), "new text weighed its breaks together: {lines:?}");
}

/// The every-line composer keeps a word on a line a little wider than the box and tightens the
/// line's word spaces so it ends at the edge, as the reference does (measured: a 30-character line
/// in a box 29 characters wide stays whole).
#[test]
fn a_slightly_over_full_line_keeps_its_word_and_tightens_its_spaces() {
    let first = "Every morning the baker opened";
    let text = format!("{first} the shop");
    let mut s = session();
    let probe = box_text(&mut s, first, 400.0);
    let probe = text_layer(&s, probe);
    let (whole, space) = (measured(&probe, first), measured(&probe, "a a") - measured(&probe, "aa"));
    assert!(space > 0.0, "a space has no advance");
    // Narrower than the line by a little of its four spaces: they can tighten by that much, and
    // moving "opened" down would leave far more space free on the line.
    let width = whole - space * 0.3;
    let id = box_text(&mut s, &text, width);
    let lines = lines(&s, id);
    assert_eq!(lines.first().map(String::as_str), Some(first), "the over-full line lost its last word: {lines:?}");
    let widths = line_widths(&text_layer(&s, id));
    assert!(widths[0] <= width + 0.5, "the over-full line ({}) runs past the {width} px box", widths[0]);
    assert!(widths[0] < whole, "the line's spaces did not tighten");
    // Single-line breaking moves the word down.
    assert_ne!(greedy_lines(&text, width).first().map(String::as_str), Some(first));
}

/// The over-full last line of justified-right paragraph text starts at the box's left edge and
/// ends at its right edge, as the same line set flush left does: it is aligned after its spaces
/// tighten, not before.
#[test]
fn an_over_full_last_line_justified_right_stays_inside_the_box() {
    let text = "Every morning the baker opened";
    let mut s = session();
    let probe = box_text(&mut s, text, 400.0);
    let probe = text_layer(&s, probe);
    let (whole, space) = (measured(&probe, text), measured(&probe, "a a") - measured(&probe, "aa"));
    let width = whole - space * 0.3;
    let id = box_text(&mut s, text, width);
    assert_eq!(lines(&s, id), [text], "the over-full line lost its last word");
    let span = |s: &Session| {
        let l = photocraft_text::TextEngine::new().layout(&text_layer(s, id), 72.0);
        (l.lines[0].x0, l.lines[0].x1)
    };
    let left = span(&s);
    s.edit("Justify right", |doc, _| {
        let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a type layer") };
        t.paragraphs.iter_mut().for_each(|p| p.style.align = photocraft_doc::text::TextAlign::JustifyRight);
        Ok(())
    })
    .unwrap();
    let right = span(&s);
    assert!((right.0 - left.0).abs() < 0.5, "the justified-right line starts at {} instead of the box edge at {}", right.0, left.0);
    assert!((right.1 - left.1).abs() < 0.5, "the justified-right line ends at {} instead of {}", right.1, left.1);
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
    let mut s = session();
    let id = box_text(&mut s, TEXT, 260.0);
    set_composer(&mut s, id, false);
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

/// Sets every paragraph's composer.
fn set_composer(s: &mut Session, id: LayerId, every_line: bool) {
    s.edit("Set the composer", |doc, _| {
        let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a type layer") };
        t.paragraphs = t.paragraph_runs();
        t.paragraphs.iter_mut().for_each(|p| p.style.every_line_composer = every_line);
        Ok(())
    })
    .unwrap();
}

/// The lines of `text` in a box `width` px wide with the single-line composer (every line filled as
/// far as it goes).
fn greedy_lines(text: &str, width: f32) -> Vec<String> {
    let mut s = session();
    let id = box_text(&mut s, text, width);
    set_composer(&mut s, id, false);
    lines(&s, id)
}

/// The words of each line.
fn words(lines: &[String]) -> Vec<Vec<String>> {
    lines.iter().map(|l| l.split_whitespace().map(str::to_string).collect()).collect()
}

/// Text breaks where a line may break other than after a space, as single-line breaking does: a
/// hyphenated compound is split at its hyphens instead of moving down whole, which left a line
/// more than the single-line composer needs.
#[test]
fn paragraph_text_breaks_after_hyphens_and_slashes() {
    for (text, width) in [
        ("alpha beta state-of-the-art delta epsilon", 140.0),
        ("alpha beta path/to/somewhere delta epsilon", 130.0),
        ("gamma\u{2014}delta\u{2014}epsilon zeta eta", 120.0),
    ] {
        let mut s = session();
        let id = box_text(&mut s, text, width);
        let every = lines(&s, id);
        let greedy = greedy_lines(text, width);
        assert!(every.len() <= greedy.len(), "{text:?}: {every:?} takes more lines than {greedy:?}");
    }
}

/// A planned break after a hyphen is where the line ends: the compound is split, not moved down
/// whole.
#[test]
fn a_hyphenated_compound_is_split_at_its_hyphens() {
    let text = "alpha beta state-of-the-art delta epsilon";
    let mut s = session();
    let id = box_text(&mut s, text, 140.0);
    let every = lines(&s, id);
    assert_eq!(every.len(), greedy_lines(text, 140.0).len(), "{every:?}");
    assert!(every.iter().any(|l| l.ends_with('-')), "no line ends at a hyphen: {every:?}");
}

/// The plan never takes more lines than single-line breaking: the last line of a box that used to
/// fit would fall below it (box text drops a line whose baseline is below the box).
#[test]
fn the_plan_never_takes_more_lines_than_single_line_breaking() {
    let text = "understanding in the and a a in by in internationalization and in of and internationalization and the";
    let mut s = session();
    let id = box_text(&mut s, text, 193.0);
    let every = lines(&s, id);
    let greedy = greedy_lines(text, 193.0);
    assert!(every.len() <= greedy.len(), "{every:?} against {greedy:?}");
    assert_eq!(every.join(" "), text);
}

/// The x of each word's first glyph, per line.
fn word_xs(t: &TextLayer) -> Vec<Vec<f32>> {
    let layout = photocraft_text::TextEngine::new().layout(t, 72.0);
    layout
        .lines
        .iter()
        .map(|line| {
            let r = line.range.clone();
            let starts_word = |i: usize| t.text.as_bytes()[i] != b' ' && (i == r.start || t.text.as_bytes()[i - 1] == b' ');
            layout.glyphs.iter().zip(&layout.glyph_ranges).filter(|(_, range)| r.contains(&range.start) && starts_word(range.start)).map(|(g, _)| g.x).collect()
        })
        .collect()
}

/// Every gap of a justified line is as wide as the others, and a line with one gap is justified
/// too: the replayed line takes its trailing space as fitting.
#[test]
fn justified_lines_stretch_every_gap_alike() {
    for (text, width) in [(TEXT.to_string(), 260.0), (["wonderful elephants"; 6].join(" "), 185.0)] {
        let mut s = session();
        let id = box_text(&mut s, &text, width);
        let left = word_xs(&text_layer(&s, id));
        s.edit("Justify", |doc, _| {
            let LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("not a type layer") };
            t.paragraphs.iter_mut().for_each(|p| p.style.align = photocraft_doc::text::TextAlign::JustifyLeft);
            Ok(())
        })
        .unwrap();
        let justified = word_xs(&text_layer(&s, id));
        assert_eq!(left.len(), justified.len());
        let mut checked = 0;
        for (l, j) in left.iter().zip(&justified).take(left.len() - 1) {
            assert_eq!(l.len(), j.len());
            // How much each gap grew.
            let growth: Vec<f32> = (1..l.len()).map(|k| (j[k] - j[k - 1]) - (l[k] - l[k - 1])).collect();
            let Some(first) = growth.first() else { continue };
            assert!(*first > 0.5, "a line with {} gaps was not justified: {growth:?}", growth.len());
            assert!(growth.iter().all(|g| (g - first).abs() < 0.05), "the gaps of a justified line differ: {growth:?}");
            checked += 1;
        }
        assert!(checked > 0, "{text:?} had no line to justify");
    }
}

/// Two spaces where a line wraps keep the plan, as one space does.
#[test]
fn two_spaces_where_a_line_wraps_keep_the_planned_breaks() {
    let one = {
        let mut s = session();
        let id = box_text(&mut s, TEXT, 260.0);
        words(&lines(&s, id))
    };
    let two = {
        let mut s = session();
        let id = box_text(&mut s, &TEXT.replace("language ", "language  "), 260.0);
        words(&lines(&s, id))
    };
    assert_eq!(one, two);
}

/// A paragraph of some 20 KB keeps its planned breaks: the running sums of the candidate advances
/// don't lose the slack the replay fits the planned lines with.
#[test]
fn a_long_paragraph_keeps_the_planned_breaks() {
    let text = [TEXT; 150].join(" ");
    let mut s = session();
    let id = box_text(&mut s, &text, 260.0);
    let every = lines(&s, id);
    assert_ne!(every, greedy_lines(&text, 260.0), "{} lines filled as far as they go", every.len());
}

/// One word wider than the line breaks only its own hard line greedily; the others keep the plan.
#[test]
fn an_over_wide_word_leaves_the_other_hard_lines_planned() {
    let planned = {
        let mut s = session();
        let id = box_text(&mut s, TEXT, 260.0);
        lines(&s, id)
    };
    // Forced line breaks keep the three hard lines in one paragraph.
    let text = format!("{TEXT}\u{3}{}\u{3}{TEXT}", "x".repeat(80));
    let mut s = session();
    let id = box_text(&mut s, &text, 260.0);
    let all: Vec<String> = lines(&s, id).iter().map(|l| l.trim_end_matches('\u{3}').to_string()).collect();
    assert!(all.len() > planned.len() * 2, "{all:?}");
    assert_eq!(all[..planned.len()], planned[..], "the first hard line lost its planned breaks");
    assert_eq!(all[all.len() - planned.len()..], planned[..], "the last hard line lost its planned breaks");
}

/// Paragraph text that ends with a forced line break keeps its planned breaks: the empty line
/// after the break is set as planned too.
#[test]
fn a_forced_line_break_at_the_end_keeps_the_planned_breaks() {
    let planned = {
        let mut s = session();
        let id = box_text(&mut s, TEXT, 260.0);
        lines(&s, id)
    };
    assert_ne!(planned, greedy_lines(TEXT, 260.0), "the text needs planned breaks");
    let mut s = session();
    let id = box_text(&mut s, &format!("{TEXT}\u{3}"), 260.0);
    let all: Vec<String> = lines(&s, id).iter().map(|l| l.trim_end_matches('\u{3}').to_string()).collect();
    assert_eq!(all[..planned.len()], planned[..], "the text before the forced line break lost its planned breaks");
}

/// A space that is not an ordinary one (an en space) ends a planned line like any other break.
#[test]
fn a_planned_break_at_an_en_space_keeps_the_plan() {
    let plain = {
        let mut s = session();
        let id = box_text(&mut s, TEXT, 260.0);
        words(&lines(&s, id))
    };
    let en = {
        let mut s = session();
        let id = box_text(&mut s, &TEXT.replace("language ", "language\u{2002}"), 260.0);
        words(&lines(&s, id))
    };
    assert_eq!(plain, en);
}

/// A native file with one type layer whose paragraph stores no composer (saved before the setting
/// existed), while the PSD data it keeps says every-line.
fn older_file() -> (tempfile::TempDir, std::path::PathBuf, LayerId) {
    use photocraft_doc::text::{ParagraphRun, ParagraphStyle};
    use photocraft_doc::{Document, Layer};
    let file = TextLayer {
        text: "Hello".into(),
        paragraphs: vec![ParagraphRun { len: 5, style: ParagraphStyle { every_line_composer: true, ..Default::default() } }],
        ..Default::default()
    };
    let kept = std::sync::Arc::new(photocraft_text::psd::build_tysh(&file, 72.0, None).unwrap());
    // Saved while still marked, the paragraph's composer is left out, as an earlier build's file has it.
    let marked =
        TextLayer { psd_raw: Some(kept), paragraphs: vec![ParagraphRun { len: 5, style: ParagraphStyle::default() }], composer_unstored: vec![true], ..file };
    let mut doc = Document::new("composer", photocraft_doc::Size::new(10, 10), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let layer = Layer::new("Type", LayerContent::Text(marked));
    let id = layer.id;
    doc.layers.push(layer);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("older.pcraft");
    std::fs::write(&path, photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap()).unwrap();
    (dir, path, id)
}

/// A paragraph loaded from a native file that stored no composer for it (saved before the setting
/// existed) takes the one its layer's kept PSD data holds when the document is opened and when it
/// is reverted: the next edit would otherwise lay it out, and write it back, as single-line.
#[test]
fn a_paragraph_without_a_stored_composer_opens_with_the_kept_psd_composer() {
    let (_dir, path, id) = older_file();
    let mut s = Session::new();
    s.execute("file.openAs", json!({"path": path.to_str().unwrap()})).unwrap();
    for opened in ["opened", "reverted"] {
        let t = text_layer(&s, id);
        assert!(t.paragraphs[0].style.every_line_composer, "{opened}: the kept data's composer was not taken");
        assert!(t.composer_unstored.is_empty(), "{opened}");
        s.execute("layer.setProps", json!({"layer": id.0, "opacity": 0.5})).unwrap();
        s.execute("file.revert", json!({})).unwrap();
    }
}

/// A paragraph with no stored composer on a layer that keeps no PSD data (type made in PhotoCraft
/// by a build that filled each line) opens with the single-line composer, so its stored line
/// breaks stay as drawn.
#[test]
fn a_paragraph_without_a_stored_composer_and_no_kept_data_opens_as_single_line() {
    use photocraft_doc::text::{ParagraphRun, ParagraphStyle};
    use photocraft_doc::{Document, Layer};
    let loaded = TextLayer {
        text: "Hello".into(),
        paragraphs: vec![ParagraphRun { len: 5, style: ParagraphStyle::default() }],
        composer_unstored: vec![true],
        ..Default::default()
    };
    let mut doc = Document::new("composer", photocraft_doc::Size::new(10, 10), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let layer = Layer::new("Type", LayerContent::Text(loaded));
    let id = layer.id;
    doc.layers.push(layer);
    let mut s = Session::new();
    s.add_document(doc, None);
    let t = text_layer(&s, id);
    assert!(!t.paragraphs[0].style.every_line_composer, "a layer without kept data did not open as single-line");
    assert!(t.composer_unstored.is_empty());
}

/// A layer with text and no paragraph runs loaded from a native file (an earlier build laid it
/// out by filling each line) opens with the single-line composer on its implied paragraph.
#[test]
fn text_without_paragraph_runs_and_kept_data_opens_as_single_line() {
    use photocraft_doc::{Document, Layer};
    let loaded = TextLayer { text: "Hello".into(), composer_unstored: vec![true], ..Default::default() };
    let mut doc = Document::new("composer", photocraft_doc::Size::new(10, 10), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let layer = Layer::new("Type", LayerContent::Text(loaded));
    let id = layer.id;
    doc.layers.push(layer);
    let mut s = Session::new();
    s.add_document(doc, None);
    let t = text_layer(&s, id);
    assert!(t.paragraph_runs().iter().all(|p| !p.style.every_line_composer), "a layer without paragraph runs did not open as single-line");
    assert!(t.composer_unstored.is_empty());
}

/// #31541: such a file's paragraph has its kept composer too when it reaches the document as the
/// contents of a smart object that is converted to layers.
#[test]
fn contents_converted_to_layers_take_the_kept_psd_composer() {
    let (_dir, path, _) = older_file();
    let mut s = session();
    s.execute("file.placeEmbedded", json!({"path": path.to_str().unwrap()})).unwrap();
    s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap();
    let mut layers: Vec<&photocraft_doc::Layer> = s.active().unwrap().doc.layers.iter().collect();
    let mut found = None;
    while let Some(l) = layers.pop() {
        match &l.content {
            LayerContent::Text(t) => found = Some(t.clone()),
            LayerContent::Group(g) => layers.extend(g.children.iter()),
            _ => {}
        }
    }
    let t = found.expect("the type layer is in the document");
    assert!(t.paragraph_runs().iter().all(|p| p.style.every_line_composer), "the kept data's composer was not taken");
}

/// The layout of the layer with the single-line composer, then with the every-line one: each
/// line's text range and width.
fn both_composers(s: &mut Session, id: LayerId) -> [Vec<(std::ops::Range<usize>, f32)>; 2] {
    [false, true].map(|every| {
        set_composer(s, id, every);
        let l = photocraft_text::TextEngine::new().layout(&text_layer(s, id), 72.0);
        l.lines.iter().map(|l| (l.range.clone(), l.x1 - l.x0)).collect()
    })
}

/// Vertical text keeps filling each line (not measured in the reference, #31541).
#[test]
fn vertical_paragraph_text_fills_each_line() {
    let mut s = session();
    let made = s
        .execute("type.create", json!({"box": [8, 8, 380, 260], "text": TEXT, "size": 14, "font": "Inter", "orientation": "vertical", "rotateRoman": true}))
        .unwrap();
    let [single, every] = both_composers(&mut s, LayerId(made["layer"].as_u64().unwrap()));
    assert!(single.len() > 2, "{single:?}");
    assert_eq!(single, every);
}

/// Text the composer can't plan (a right-to-left word in it) keeps its word spaces too, also where
/// wide kerning takes a line past the box.
#[test]
fn text_that_is_not_planned_keeps_its_word_spaces() {
    let mut s = session();
    let id = new_box_text(&mut s, "one two three \u{5D0}\u{5D1}\u{5D2} four five six seven", 120.0);
    s.execute("type.setStyle", json!({"layer": id.0, "direction": "ltr"})).unwrap();
    s.execute("type.setStyle", json!({"layer": id.0, "range": [1, 2], "kerning": 3000})).unwrap();
    let [single, every] = both_composers(&mut s, id);
    assert!(single.iter().any(|(_, w)| *w > 121.0), "no line runs past the box: {single:?}");
    assert_eq!(single, every);
}

/// The spaces after a leading no-break space don't tighten, so they are no reason to keep a word on
/// a line it doesn't fit.
#[test]
fn spaces_after_a_leading_no_break_space_are_no_room() {
    let text = "\u{A0}        letters";
    let mut s = session();
    let probe = new_box_text(&mut s, text, 300.0);
    let probe = text_layer(&s, probe);
    let space = measured(&probe, "a b") - measured(&probe, "ab");
    let width = measured(&probe, text) - space;
    let id = box_text(&mut s, text, width);
    let widths = line_widths(&text_layer(&s, id));
    assert!(widths.iter().all(|w| *w <= width + 0.1), "a line runs past the {width} px box: {widths:?}");
}
