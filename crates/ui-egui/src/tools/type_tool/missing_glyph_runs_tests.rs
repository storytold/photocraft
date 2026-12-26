//! Typed fallback must reach the layer, rather than only the text renderer.

use crate::PhotocraftApp;
use photocraft_doc::LayerId;
use photocraft_text::fonts::{DEFAULT_FAMILY, MONO_FAMILY};
use serde_json::json;

use craft::text::ui::editor::{EditKind, TextEditorHost};

use super::super::{commit, commit_tests, host::LayerHost, text_layer, values};

const MISSING: &str = "\u{250}"; // Bundled Inter covers this letter, JetBrains Mono does not.

fn fixture() -> (Box<PhotocraftApp>, LayerId) {
    // The fallback is looked up only once the font scan is done (`photocraft_text::try_shared`).
    // Under `cargo test` the scan runs on a background thread and may not be done when the
    // typing starts (nextest skips it), so wait for it.
    let _ = photocraft_text::shared();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.run("type.create", json!({"text": "x", "font": MONO_FAMILY, "size": 18})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    commit_tests::edit_active(&mut app);
    let edit = app.ui.text_edit.as_mut().unwrap();
    edit.anchor = 1;
    edit.caret = 1;
    (app, id)
}

fn runs(app: &PhotocraftApp, id: LayerId) -> Vec<(String, String)> {
    let layer = text_layer(&app.session.active().unwrap().doc, id).unwrap();
    let mut at = 0;
    layer
        .char_runs()
        .into_iter()
        .map(|run| {
            let end = at + run.len;
            let text = layer.text[at..end].to_owned();
            at = end;
            (text, run.style.font_family)
        })
        .collect()
}

fn assert_runs(app: &PhotocraftApp, id: LayerId, expected: &[(&str, &str)]) {
    let actual = runs(app, id);
    let readable: Vec<_> = actual.iter().map(|(text, family)| (text.as_str(), family.as_str())).collect();
    assert_eq!(readable, expected);
}

#[test]
fn typed_fallback_records_a_run_and_keeps_the_next_typing_font() {
    let (mut app, id) = fixture();
    app.ui.recent_fonts = vec!["Typeface chosen earlier".into()];
    let recent = app.ui.recent_fonts.clone();
    let before = app.session.active().unwrap().history.past_len();
    commit_tests::type_keys(&mut app, "a");
    let revision = app.session.active().unwrap().revision;
    commit_tests::type_keys(&mut app, MISSING);
    assert_eq!(app.session.active().unwrap().revision, revision + 1, "the insertion and its font are one change");
    assert_runs(&app, id, &[("xa", MONO_FAMILY), (MISSING, DEFAULT_FAMILY)]);
    assert_eq!(values::bar_character_values(&app).family.as_deref(), Some(DEFAULT_FAMILY));
    commit_tests::type_keys(&mut app, "b");
    assert_runs(&app, id, &[("xa", MONO_FAMILY), (MISSING, DEFAULT_FAMILY), ("b", MONO_FAMILY)]);
    assert_eq!(values::bar_character_values(&app).family.as_deref(), Some(MONO_FAMILY));
    assert_eq!(app.ui.recent_fonts, recent);
    commit(&mut app);
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "normal session coalescing");
    assert!(app.session.undo());
    assert_runs(&app, id, &[("x", MONO_FAMILY)]);
}

#[test]
fn font_picked_after_erasing_a_fallback_character_applies_to_the_next_typing() {
    let (mut app, id) = fixture();
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    commit_tests::type_keys(&mut app, MISSING);
    crate::canvas::testing::key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    assert!(text_layer(&app.session.active().unwrap().doc, id).unwrap().text.is_empty());
    super::super::defaults::apply(&mut app, json!({"font": DEFAULT_FAMILY}), None);
    assert_eq!(values::bar_character_values(&app).family.as_deref(), Some(DEFAULT_FAMILY));
    commit_tests::type_keys(&mut app, "a");
    assert_runs(&app, id, &[("a", DEFAULT_FAMILY)]);
}

#[test]
fn fallback_applies_to_ime_commit_and_leaves_paste_and_protection_off_alone() {
    let (mut app, id) = fixture();
    let with_probe = format!("x{MISSING}");
    // A paste and marked IME text still inherit the requested font.
    assert!(LayerHost::new(&mut app, id).replace(1..1, MISSING, EditKind::Pasted).is_some());
    assert_runs(&app, id, &[(with_probe.as_str(), MONO_FAMILY)]);
    commit_tests::ime(&mut app, egui::ImeEvent::Preedit { text: MISSING.into(), active_range_chars: None });
    let preedit = format!("{with_probe}{MISSING}");
    assert_runs(&app, id, &[(preedit.as_str(), MONO_FAMILY)]);
    commit_tests::ime(&mut app, egui::ImeEvent::Commit(MISSING.into()));
    assert_runs(&app, id, &[(with_probe.as_str(), MONO_FAMILY), (MISSING, DEFAULT_FAMILY)]);
    commit(&mut app);
    assert_eq!(app.ui.tool_options.type_font, DEFAULT_FAMILY);

    let (mut off, off_id) = fixture();
    off.session.edit_prefs(|prefs| prefs.type_.missing_glyph_protection = false);
    commit_tests::type_keys(&mut off, MISSING);
    assert_runs(&off, off_id, &[(with_probe.as_str(), MONO_FAMILY)]);
    off.session.edit_prefs(|prefs| prefs.type_.missing_glyph_protection = true);
}

#[test]
fn fallback_checks_the_glyph_rendered_by_caps() {
    let beta_symbol = "\u{03d0}"; // JetBrains Mono covers capital Beta but not the lowercase beta symbol.
    let (mut plain, id) = fixture();
    commit_tests::type_keys(&mut plain, beta_symbol);
    assert_runs(&plain, id, &[("x", MONO_FAMILY), (beta_symbol, DEFAULT_FAMILY)]);

    for caps in ["all", "small"] {
        let (mut app, id) = fixture();
        app.run("type.setStyle", json!({"layer": id.0, "caps": caps})).unwrap();
        commit_tests::type_keys(&mut app, beta_symbol);
        let actual = runs(&app, id);
        let text: String = actual.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(text, format!("x{beta_symbol}"), "{caps} preserves the typed character");
        assert!(actual.iter().all(|(_, family)| family == MONO_FAMILY), "{caps}: {actual:?}");
    }
}
