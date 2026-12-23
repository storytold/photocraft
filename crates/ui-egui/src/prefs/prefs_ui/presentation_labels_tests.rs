//! #25953: Preferences › Interface › Presentation labels its rows "UI Language", "UI Font Size" and "UI Scaling", as the
//! reference application does, in that order, and the search finds them by the old words and the new ones.
use craft::i18n::Folder;
use craft::i18n::matcher::Matcher;
use craft::ui::patterns::preferences::{PreferencesModel, SettingsDocument, row_matches};
use egui::vec2;

use super::fields::{PrefPages, rules};
use super::tests::{app_with_store, prefs_harness};

/// The texts the last frame painted, without a trailing colon, with each one's top edge.
fn painted(h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>) -> Vec<(String, f32)> {
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, f32)>) {
        match shape {
            egui::Shape::Text(text) => out.push((text.galley.text().trim_end_matches(':').to_owned(), text.galley.rect.translate(text.pos.to_vec2()).top())),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().map(|clipped| &clipped.shape).for_each(|shape| collect(shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, &mut out));
    out
}

#[test]
fn the_presentation_rows_read_ui_language_ui_font_size_and_ui_scaling() {
    let (_, files) = app_with_store();
    let h = prefs_harness(&files, "interface", vec2(1280.0, 800.0), |_| {});
    let texts = painted(&h);
    // The Presentation rows are those under the Presentation heading.
    let heading = texts.iter().find(|(text, _)| text == "Presentation").map(|(_, top)| *top);
    assert!(heading.is_some(), "the Presentation heading is painted");
    let below = heading.unwrap_or_default();
    let top = |name: &str| texts.iter().find(|(text, top)| text == name && *top > below).map(|(_, top)| *top);
    let tops: Vec<Option<f32>> = ["UI Language", "UI Font Size", "UI Scaling"].iter().map(|name| top(name)).collect();
    assert!(tops.iter().all(Option::is_some), "all three labels are painted: {tops:?}");
    let tops: Vec<f32> = tops.into_iter().flatten().collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "in this order, top to bottom: {tops:?}");
    for old in ["Language", "UI font size", "UI scale"] {
        assert!(top(old).is_none(), "the old label {old:?} is gone");
    }
}

#[test]
fn the_search_finds_the_presentation_rows_by_the_old_and_the_new_words() {
    let doc = SettingsDocument::new(PrefPages::default()).expect("the default preferences").rules(rules(&egui::Context::default()));
    let pages = PreferencesModel::pages(&doc);
    for (query, key) in [
        ("Language", "interface.language"),
        ("UI Language", "interface.language"),
        ("font size", "interface.uiFontSize"),
        ("UI Font Size", "interface.uiFontSize"),
        ("scale", "interface.uiScale"),
        ("UI Scaling", "interface.uiScale"),
    ] {
        let matcher = Matcher::new(&Folder::new("en"), query);
        let found: Vec<&str> = pages.iter().flat_map(|p| &p.groups).flat_map(|g| &g.rows).filter(|r| row_matches(&matcher, r)).map(|r| r.key).collect();
        assert!(found.contains(&key), "searching {query:?} finds {key}: {found:?}");
    }
}

/// #26502: UI Font Size is one row, under Presentation, as in the reference application; the shared Appearance group
/// above leaves its own out.
#[test]
fn ui_font_size_is_one_row_under_presentation() {
    let (_, files) = app_with_store();
    let h = prefs_harness(&files, "interface", vec2(1280.0, 800.0), |_| {});
    let texts = painted(&h);
    let heading = texts.iter().find(|(text, _)| text == "Presentation").map(|(_, top)| *top);
    assert!(heading.is_some(), "the Presentation heading is painted");
    let rows: Vec<f32> = texts.iter().filter(|(text, _)| text == "UI Font Size").map(|(_, top)| *top).collect();
    assert_eq!(rows.len(), 1, "one UI Font Size row: {rows:?}");
    assert!(rows.iter().all(|top| *top > heading.unwrap_or_default()), "under Presentation: {rows:?} {heading:?}");
}
