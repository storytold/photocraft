//! #18310: Type › OpenType's Japanese 78 / Expert / Traditional rows. They share one value per
//! character run (default, 78, expert or traditional form): choosing one replaces the others,
//! choosing the set one again goes back to the default form, and the rows are available only when
//! the run's language is Japanese and its font has the form's feature.

use super::*;

const ROWS: [(&str, &str); 3] =
    [("type.openType.japanese78", "jp78"), ("type.openType.japaneseExpert", "expt"), ("type.openType.japaneseTraditional", "trad")];

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    s
}

fn layer(s: &mut Session, text: &str) -> LayerId {
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": text, "size": 36, "language": "ja"})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

fn text(s: &Session, id: LayerId) -> &TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        c => panic!("not text: {}", c.kind_name()),
    }
}

/// The Japanese form tags that are on at character `ci`.
fn tags_at(s: &Session, id: LayerId, ci: usize) -> Vec<&'static str> {
    let st = style_at(text(s, id), ci).unwrap();
    JAPANESE_FORM_TAGS.into_iter().filter(|tag| feature_on(&st, tag)).collect()
}

#[test]
fn choosing_a_form_replaces_the_other_and_choosing_it_again_restores_the_default() {
    let mut s = session();
    let id = layer(&mut s, "辻辺");
    for (cmd, tag) in ROWS {
        let r = s.execute(cmd, json!({})).unwrap();
        assert_eq!(r["on"], true, "{cmd}");
        assert_eq!(tags_at(&s, id, 0), [tag], "{cmd}: only the chosen form is on");
        assert_eq!(tags_at(&s, id, 1), [tag], "{cmd}: on every character");
    }
    // Traditional is set: choosing it again is the default form, no Japanese tag left.
    let r = s.execute("type.openType.japaneseTraditional", json!({})).unwrap();
    assert_eq!(r["on"], false);
    assert!(tags_at(&s, id, 0).is_empty());
    assert_eq!(japanese_form_at(text(&s, id), 0), JapaneseForm::Default);
}

#[test]
fn the_form_leaves_the_other_features_alone() {
    let mut s = session();
    let id = layer(&mut s, "辻");
    s.execute("type.openType.stylisticSets.set1", json!({})).unwrap();
    s.execute("type.openType.japaneseExpert", json!({})).unwrap();
    s.execute("type.openType.japanese78", json!({})).unwrap();
    let st = style_at(text(&s, id), 0).unwrap();
    assert!(feature_on(&st, "ss01") && st.ligatures, "the other features stay");
    // Shaping gets the chosen form's tag and no other Japanese form tag.
    let japanese: Vec<_> = st.features.iter().filter(|f| JAPANESE_FORM_TAGS.contains(&f.tag.as_str())).map(|f| f.tag.as_str()).collect();
    assert_eq!(japanese, ["jp78"]);
}

#[test]
fn a_range_changes_only_its_characters_and_reads_its_start() {
    let mut s = session();
    let id = layer(&mut s, "辻辻辻辻");
    s.execute("type.openType.japaneseExpert", json!({"range": [1, 3]})).unwrap();
    let forms: Vec<_> = (0..4).map(|i| japanese_form_at(text(&s, id), i)).collect();
    use JapaneseForm::{Default as D, Expert as E};
    assert_eq!(forms, [D, E, E, D]);
    // The range starts on the expert form, so choosing it again goes back to the default there.
    let r = s.execute("type.openType.japaneseExpert", json!({"range": [2, 4]})).unwrap();
    assert_eq!(r["on"], false);
    let forms: Vec<_> = (0..4).map(|i| japanese_form_at(text(&s, id), i)).collect();
    assert_eq!(forms, [D, E, D, D]);
}

#[test]
fn several_layers_follow_the_active_one_and_change_in_one_history_step() {
    let mut s = session();
    let a = layer(&mut s, "辻");
    let b = layer(&mut s, "辻");
    // Only the active layer (b, made last) has the expert form.
    s.execute("type.openType.japaneseExpert", json!({"layer": b.0})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(b));
    let before = s.active().unwrap().history.entries().len();
    // The active layer has it, so the choice is the default form for both.
    let r = s.execute("type.openType.japaneseExpert", json!({"layers": [a.0, b.0]})).unwrap();
    assert_eq!(r["on"], false);
    assert!(tags_at(&s, a, 0).is_empty() && tags_at(&s, b, 0).is_empty());
    // Now neither has it: both get it, in one step.
    s.execute("type.openType.japaneseExpert", json!({"layers": [a.0, b.0]})).unwrap();
    assert_eq!(tags_at(&s, a, 0), ["expt"]);
    assert_eq!(tags_at(&s, b, 0), ["expt"]);
    assert_eq!(s.active().unwrap().history.entries().len(), before + 2, "one step per choice");
    assert!(s.undo());
    assert!(tags_at(&s, a, 0).is_empty() && tags_at(&s, b, 0).is_empty(), "one undo takes both back");
}

#[test]
fn on_false_clears_only_the_runs_with_that_form() {
    let mut s = session();
    let id = layer(&mut s, "辻辻");
    s.execute("type.openType.japanese78", json!({"range": [0, 1]})).unwrap();
    s.execute("type.openType.japaneseTraditional", json!({"range": [1, 2]})).unwrap();
    s.execute("type.openType.japanese78", json!({"on": false})).unwrap();
    assert!(tags_at(&s, id, 0).is_empty(), "78 cleared");
    assert_eq!(tags_at(&s, id, 1), ["trad"], "the traditional form stays");
}

#[test]
fn the_form_survives_a_pcraft_round_trip() {
    let mut s = session();
    let id = layer(&mut s, "辻");
    s.execute("type.openType.japaneseTraditional", json!({})).unwrap();
    let bytes = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
    let doc = photocraft_format::load_from_bytes(&bytes).unwrap();
    let Some(LayerContent::Text(t)) = doc.layer(id).map(|l| &l.content) else { panic!("text layer lost") };
    assert_eq!(japanese_form_at(t, 0), JapaneseForm::Traditional);
}

#[test]
fn a_row_needs_japanese_text_and_the_font_feature() {
    let style = |lang: Option<&str>| photocraft_doc::text::CharStyle { language: lang.map(str::to_string), ..Default::default() };
    let has = |_: &photocraft_doc::text::CharStyle, _: &str| true;
    let lacks = |_: &photocraft_doc::text::CharStyle, _: &str| false;
    for form in JapaneseForm::ROWS {
        assert!(japanese_form_available(&style(Some("ja")), form, has), "{form:?}");
        assert!(japanese_form_available(&style(Some("ja-JP")), form, has), "{form:?}: a region subtag");
        assert!(!japanese_form_available(&style(Some("en")), form, has), "{form:?}: a Japanese font with English is greyed");
        assert!(!japanese_form_available(&style(None), form, has), "{form:?}: no language is greyed");
        assert!(!japanese_form_available(&style(Some("ja")), form, lacks), "{form:?}: a font without the feature is greyed");
    }
    // The probe is asked for the form's own tag.
    let asked = std::cell::RefCell::new(Vec::new());
    for form in JapaneseForm::ROWS {
        japanese_form_available(&style(Some("ja")), form, |_, tag| {
            asked.borrow_mut().push(tag.to_string());
            true
        });
    }
    assert_eq!(asked.into_inner(), JAPANESE_FORM_TAGS);
    // A Latin font with Japanese as the language: the font lookup finds no form feature.
    let latin = photocraft_doc::text::CharStyle { font_family: "Inter".into(), ..style(Some("ja")) };
    let mut eng = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(JapaneseForm::ROWS.into_iter().all(|f| !japanese_form_available(&latin, f, |st, tag| eng.fonts.style_has_feature(st, tag))));
}

/// The forms swap glyphs without changing the line width. Needs an installed Japanese font with
/// `expt`; machines without one skip the comparison.
#[test]
fn the_expert_form_keeps_the_line_width() {
    let mut eng = photocraft_text::TextEngine::with_system_fonts();
    let candidates = ["Yu Gothic", "Meiryo", "MS Gothic", "Hiragino Sans", "Noto Sans CJK JP", "Source Han Sans", "IPAexGothic"];
    let found = candidates.into_iter().find(|family| {
        let st = photocraft_doc::text::CharStyle { font_family: (*family).into(), ..Default::default() };
        eng.has_family(family) && eng.fonts.style_has_feature(&st, "expt")
    });
    let Some(family) = found else {
        eprintln!("skipped: no installed Japanese font with expt");
        return;
    };
    let mut s = session();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": "辻辺逗", "size": 36, "font": family, "language": "ja"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let width = |eng: &mut photocraft_text::TextEngine, t: &TextLayer| {
        let l = eng.layout(t, 72.0);
        l.lines.iter().map(|line| line.x1 - line.x0).sum::<f32>()
    };
    let plain = text(&s, id).clone();
    s.execute("type.openType.japaneseExpert", json!({})).unwrap();
    let expert = text(&s, id).clone();
    let (before, after) = (width(&mut eng, &plain), width(&mut eng, &expert));
    assert!(before > 0.0, "{family} lays the text out");
    assert!((after - before).abs() < 0.01, "{family}: width {before} -> {after}");
}
