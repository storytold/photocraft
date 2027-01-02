//! #18312: the Japanese rows of Type › OpenType. Kana (`hkna`) and Roman Italics (`ital`) are
//! engine toggles that follow the target rules of the other OpenType rows, are enabled only for a
//! Japanese run, and leave faux italic and the font style alone. Proportional Metrics stays greyed
//! and checked, as measured.

use super::*;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "depth": 8, "background": "white"})).unwrap();
    s
}

/// A face with both features of the rows: Inter with `ss01` renamed `hkna` and `ss02` renamed `ital`.
const KANA_ITALICS_FONT: &str = "Kana Italics Test";
/// A face with `hkna` but no `ital`.
const KANA_ONLY_FONT: &str = "Kana Only Test";

/// Registers the two test faces in the shared font library the commands read.
fn register_test_fonts() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let inter = &photocraft_text::fonts::INTER_REGULAR;
        let both = photocraft_testkit::fonts::face_with_features(inter, KANA_ITALICS_FONT, &[(b"ss01", b"hkna"), (b"ss02", b"ital")]).unwrap();
        let kana = photocraft_testkit::fonts::face_with_features(inter, KANA_ONLY_FONT, &[(b"ss01", b"hkna")]).unwrap();
        let mut engine = photocraft_text::shared().lock().unwrap();
        assert_eq!(engine.fonts.register_font_data(both), [KANA_ITALICS_FONT]);
        assert_eq!(engine.fonts.register_font_data(kana), [KANA_ONLY_FONT]);
    });
}

/// A type layer in `font` whose run's text language is `language` (the Character panel's tag).
fn text_layer_in(s: &mut Session, text: &str, language: &str, font: &str) -> LayerId {
    register_test_fonts();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": text, "size": 36, "color": "#000000", "language": language, "font": font})).unwrap();
    LayerId(r["layer"].as_u64().unwrap())
}

/// A type layer whose run's text language is `language`, in a font that has `hkna` and `ital`.
fn text_layer(s: &mut Session, text: &str, language: &str) -> LayerId {
    text_layer_in(s, text, language, KANA_ITALICS_FONT)
}

fn text(s: &Session, id: LayerId) -> &TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        c => panic!("not text: {}", c.kind_name()),
    }
}

/// The OpenType tag `tag` at character `ci` of the layer `id`.
fn on_at(s: &Session, id: LayerId, ci: usize, tag: &str) -> bool {
    feature_on_at(text(s, id), ci, tag)
}

/// Every command of `specs()` under Type › OpenType, in table order.
fn open_type_rows() -> Vec<(&'static str, &'static str)> {
    specs().iter().filter(|s| s.menu == ["Type", "OpenType"]).map(|s| (s.id, s.label)).collect()
}

#[test]
fn kana_toggle_writes_hkna_on_the_run() {
    let mut s = session();
    let id = text_layer(&mut s, "カタカナ", "ja");
    assert!(!on_at(&s, id, 0, "hkna"), "off to start with");
    let r = s.execute("type.openType.kana", json!({})).unwrap();
    assert_eq!(r["feature"], "hkna");
    assert_eq!(r["on"], true);
    assert!(on_at(&s, id, 0, "hkna") && on_at(&s, id, 3, "hkna"), "the whole run");
    // The second call reads the run and toggles back off, as the other OpenType rows do.
    let r = s.execute("type.openType.kana", json!({})).unwrap();
    assert_eq!(r["on"], false);
    assert!(!on_at(&s, id, 0, "hkna"));
}

#[test]
fn roman_italics_writes_ital_and_leaves_faux_italic_and_font_style_alone() {
    let mut s = session();
    let id = text_layer(&mut s, "abc ABC 123", "ja");
    let before = text(&s, id).char_runs()[0].style.clone();
    s.execute("type.openType.romanItalics", json!({"on": true})).unwrap();
    let after = text(&s, id).char_runs()[0].style.clone();
    assert!(on_at(&s, id, 0, "ital") && on_at(&s, id, 8, "ital"));
    assert!(!after.faux_italic && !after.faux_bold, "not faux italic");
    assert_eq!(
        (after.font_family.as_str(), after.weight, after.italic),
        (before.font_family.as_str(), before.weight, before.italic),
        "the font style is unchanged"
    );
    assert_eq!((after.size_pt, after.color), (before.size_pt, before.color));
    // Faux italic the user set stays as it was.
    s.execute("type.setStyle", json!({"layer": id.0, "fauxItalic": true})).unwrap();
    assert!(text(&s, id).char_runs()[0].style.faux_italic);
    s.execute("type.openType.romanItalics", json!({})).unwrap();
    let off = text(&s, id).char_runs()[0].style.clone();
    assert!(off.faux_italic, "Roman Italics off leaves faux italic on");
    assert!(!on_at(&s, id, 0, "ital"));
}

#[test]
fn kana_and_roman_italics_follow_the_other_opentype_target_rules() {
    // Several layers: one call, one history step, every listed layer.
    let mut s = session();
    let a = text_layer(&mut s, "かな", "ja");
    let b = text_layer(&mut s, "abc", "ja");
    s.execute("type.openType.kana", json!({"layers": [a.0, b.0], "on": true})).unwrap();
    assert!(on_at(&s, a, 0, "hkna") && on_at(&s, b, 0, "hkna"));
    s.execute("type.openType.kana", json!({"layers": [a.0, b.0]})).unwrap();
    assert!(!on_at(&s, a, 0, "hkna") && !on_at(&s, b, 2, "hkna"));
    assert!(s.undo(), "one history step for the batch");
    assert!(on_at(&s, a, 0, "hkna") && on_at(&s, b, 0, "hkna"));
    // The edit-mode range: only the selected characters, as for the other rows.
    let mut s = session();
    let id = text_layer(&mut s, "abcabc", "ja");
    s.execute("type.openType.romanItalics", json!({"range": [1, 4]})).unwrap();
    let flags: Vec<bool> = (0..6).map(|i| on_at(&s, id, i, "ital")).collect();
    assert_eq!(flags, [false, true, true, true, false, false]);
}

#[test]
fn japanese_toggles_leave_runs_without_the_feature_unchanged() {
    for (command, tag) in [("type.openType.kana", "hkna"), ("type.openType.romanItalics", "ital")] {
        let mut s = session();
        let id = text_layer(&mut s, "abcd", "ja");
        s.execute("type.setStyle", json!({"layer": id.0, "range": [0, 2], "font": "Inter"})).unwrap();
        s.execute(command, json!({"on": true})).unwrap();
        assert!(!on_at(&s, id, 0, tag), "{command}: a font without {tag} must not gain the flag");
        assert!(on_at(&s, id, 2, tag), "{command}: the supported run should gain the flag");

        // An existing flag can survive a font change; toggling another run must not clear it.
        s.execute("type.setStyle", json!({"layer": id.0, "range": [0, 2], "font": KANA_ITALICS_FONT})).unwrap();
        s.execute(command, json!({"on": true})).unwrap();
        s.execute("type.setStyle", json!({"layer": id.0, "range": [0, 2], "font": "Inter"})).unwrap();
        s.execute(command, json!({"on": false})).unwrap();
        assert!(on_at(&s, id, 0, tag), "{command}: the unsupported run's existing flag must stay unchanged");
        assert!(!on_at(&s, id, 2, tag), "{command}: the supported run should turn off");
    }
}

#[test]
fn the_three_rows_are_registered_after_the_opentype_toggles() {
    let rows = open_type_rows();
    let kana = ("type.openType.kana", "Kana");
    let roman = ("type.openType.romanItalics", "Roman Italics");
    let metrics = ("type.openType.proportionalMetrics", "Proportional Metrics");
    for row in [metrics, kana, roman] {
        assert!(rows.contains(&row), "{row:?} missing from Type › OpenType: {rows:?}");
    }
    // The order of the new rows, and their place after the last toggle row the submenu has today.
    let at = |id: &str| rows.iter().position(|(row, _)| *row == id).unwrap();
    assert!(at("type.openType.fractions") < at("type.openType.proportionalMetrics"), "{rows:?}");
    assert_eq!(rows[at("type.openType.proportionalMetrics") + 1], kana, "{rows:?}");
    assert_eq!(rows[at("type.openType.kana") + 1], roman, "{rows:?}");
}

#[test]
fn kana_and_roman_italics_are_enabled_only_for_a_japanese_run() {
    let mut s = session();
    assert!(!s.is_enabled("type.openType.kana") && !s.is_enabled("type.openType.romanItalics"), "a document with no type layer");
    let en = text_layer(&mut s, "abc", "en-US");
    assert_eq!(text(&s, en).char_runs()[0].style.language.as_deref(), Some("en-US"));
    assert!(!s.is_enabled("type.openType.kana") && !s.is_enabled("type.openType.romanItalics"), "an English run");
    let zh = text_layer(&mut s, "图层", "zh-CN");
    assert_eq!(text(&s, zh).char_runs()[0].style.language.as_deref(), Some("zh-CN"));
    assert!(!s.is_enabled("type.openType.kana") && !s.is_enabled("type.openType.romanItalics"), "a Simplified Chinese run");
    let ja = text_layer(&mut s, "かな abc", "ja");
    assert_eq!(text(&s, ja).char_runs()[0].style.language.as_deref(), Some("ja"));
    assert!(s.is_enabled("type.openType.kana") && s.is_enabled("type.openType.romanItalics"), "a Japanese run");
    // A Japanese language with a region subtag reads as Japanese too.
    s.execute("type.setStyle", json!({"layer": ja.0, "language": "ja-JP"})).unwrap();
    assert!(s.is_enabled("type.openType.kana") && s.is_enabled("type.openType.romanItalics"), "ja-JP");
}

#[test]
fn kana_and_roman_italics_need_a_font_with_the_feature() {
    let mut s = session();
    let ja = text_layer_in(&mut s, "かな abc", "ja", "Inter");
    assert_eq!(text(&s, ja).char_runs()[0].style.font_family, "Inter");
    assert!(!s.is_enabled("type.openType.kana") && !s.is_enabled("type.openType.romanItalics"), "Japanese text in a font with neither feature");
    s.execute("type.setStyle", json!({"layer": ja.0, "font": KANA_ONLY_FONT})).unwrap();
    assert_eq!(text(&s, ja).char_runs()[0].style.font_family, KANA_ONLY_FONT);
    assert!(s.is_enabled("type.openType.kana"), "the font has hkna");
    assert!(!s.is_enabled("type.openType.romanItalics"), "the font has no ital");
    s.execute("type.setStyle", json!({"layer": ja.0, "font": KANA_ITALICS_FONT})).unwrap();
    assert!(s.is_enabled("type.openType.kana") && s.is_enabled("type.openType.romanItalics"), "the font has both");
}

#[test]
fn the_other_opentype_rows_keep_their_enabled_rule() {
    // Guard test, passes before and after: the Japanese gate only applies to the two new rows.
    let mut s = session();
    assert!(!s.is_enabled("type.openType.fractions") && !s.is_enabled("type.openType.kana"), "no type layer yet");
    let en = text_layer(&mut s, "abc", "en-US");
    assert!(s.is_enabled("type.openType.fractions") && s.is_enabled("type.openType.standardLigatures"), "an English run keeps the old rows");
    s.execute("type.openType.fractions", json!({"on": true})).unwrap();
    assert!(on_at(&s, en, 0, "frac"));
    assert!(!s.is_enabled("type.openType.kana") && !s.is_enabled("type.openType.romanItalics"));
}

#[test]
fn proportional_metrics_stays_greyed_in_every_state_measured() {
    // When the row ever becomes enabled was not measured, so it stays greyed everywhere.
    let mut empty = crate::session();
    assert!(!empty.is_enabled("type.openType.proportionalMetrics"), "no document open");
    assert!(empty.execute("type.openType.proportionalMetrics", json!({})).is_err(), "greyed row cannot run");
    let mut s = session();
    assert!(!s.is_enabled("type.openType.proportionalMetrics"), "a document with no type layer");
    let ja = text_layer(&mut s, "かな", "ja");
    assert!(s.is_enabled("type.openType.kana"), "the neighbouring row is enabled here");
    assert!(!s.is_enabled("type.openType.proportionalMetrics"), "a Japanese type layer");
    s.execute("type.openType.kana", json!({"on": true})).unwrap();
    assert!(!on_at(&s, ja, 0, "palt"), "the greyed row writes nothing");
}

#[test]
fn kana_is_enabled_when_any_targeted_run_is_japanese() {
    let mut s = session();
    let ja = text_layer(&mut s, "kana", "ja");
    let en = text_layer(&mut s, "abc", "en-US");
    s.execute("select.allLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(en), "the English layer is the active one");
    assert!(s.is_enabled("type.openType.kana") && s.is_enabled("type.openType.romanItalics"), "the target set holds the Japanese layer {ja:?}");
}

#[test]
fn a_layers_list_is_judged_on_the_listed_layers_not_the_selection() {
    let mut s = session();
    let ja = text_layer(&mut s, "kana", "ja");
    let en = text_layer(&mut s, "abc", "en-US");
    assert_eq!(s.active().unwrap().selected_layers(), [en], "only the English layer is selected");
    assert!(!s.is_enabled("type.openType.kana"), "the menu (no params) reads the English selection");
    for cmd in ["type.openType.kana", "type.openType.romanItalics"] {
        s.execute(cmd, json!({"layers": [ja.0], "on": true})).unwrap_or_else(|e| panic!("{cmd} on the listed Japanese layer: {e}"));
    }
    assert!(on_at(&s, ja, 0, "hkna") && on_at(&s, ja, 0, "ital"), "written to the listed layer");
    assert!(!on_at(&s, en, 0, "hkna") && !on_at(&s, en, 0, "ital"), "the selected English layer is untouched");
    // And the other way round: a Japanese selection does not let a list of English layers run.
    s.execute("layer.select", json!({"layer": ja.0})).unwrap();
    assert!(s.is_enabled("type.openType.kana"));
    assert!(s.execute("type.openType.kana", json!({"layers": [en.0], "on": true})).is_err(), "no listed run is Japanese");
    assert!(!on_at(&s, en, 0, "hkna"));
}

#[test]
fn the_toggles_write_only_the_japanese_runs() {
    let mut s = session();
    let ja = text_layer(&mut s, "kana", "ja");
    let en = text_layer(&mut s, "abc", "en-US");
    s.execute("select.allLayers", json!({})).unwrap();
    s.execute("type.openType.kana", json!({"layers": [ja.0, en.0], "on": true})).unwrap();
    assert!(on_at(&s, ja, 0, "hkna"), "the Japanese layer");
    assert!(!on_at(&s, en, 0, "hkna"), "the English layer keeps its runs untouched");
    s.execute("type.openType.kana", json!({"layers": [ja.0, en.0]})).unwrap();
    assert!(!on_at(&s, ja, 0, "hkna"), "the next click reads the Japanese run and turns it off");
    // Mixed runs in one layer: only the Japanese run of the whole-target write.
    let mixed = text_layer(&mut s, "kana abc", "ja");
    s.execute("type.setStyle", json!({"layer": mixed.0, "range": [5, 8], "language": "en-US"})).unwrap();
    s.execute("select.allLayers", json!({})).unwrap();
    s.execute("type.openType.romanItalics", json!({"layer": mixed.0, "on": true})).unwrap();
    let flags: Vec<bool> = (0..8).map(|i| on_at(&s, mixed, i, "ital")).collect();
    assert_eq!(flags, [true, true, true, true, true, false, false, false], "the English tail stays upright");
}

#[test]
fn proportional_metrics_takes_no_parameters_and_writes_nothing() {
    let mut s = session();
    let ja = text_layer(&mut s, "kana", "ja");
    for p in [json!({}), json!({"layer": ja.0}), json!({"on": true}), json!({"layer": ja.0, "range": [0, 2]})] {
        assert!(s.execute("type.openType.proportionalMetrics", p.clone()).is_err(), "{p} changes nothing");
    }
    assert!(!on_at(&s, ja, 0, "palt"), "no palt written");
    let spec = crate::commands::find("type.openType.proportionalMetrics").unwrap();
    assert!(!spec.params.contains("layer") && !spec.params.contains("on") && !spec.params.contains("range"), "advertises no parameters: {}", spec.params);
}
