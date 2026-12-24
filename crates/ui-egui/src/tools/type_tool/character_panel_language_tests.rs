//! The Character panel's Language select (#17957): it sits below the OpenType row, lists its languages in alphabetical
//! order, shows the selected layers' language (mixed where they differ), and a pick sets the language of every
//! selected type layer in one history step, or the Type tool's option without one when no type layer is selected.
//! #20244: the list has the reference application's 59 languages, and new text starts in the interface language's
//! language.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::i18n::{Lang, fixture_lang, with_language};

const SELECT: &str = "Language";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A type layer with `language` (none when `None`).
fn type_layer(app: &mut PhotocraftApp, y: u32, language: Option<&str>) -> LayerId {
    let made = app.run("type.create", json!({"text": "Hello", "font": "Inter", "size": 24, "x": 40, "y": y, "language": language})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// Two type layers with the given languages, both selected.
fn two_layers(first: Option<&str>, second: Option<&str>) -> (Box<PhotocraftApp>, [LayerId; 2]) {
    let mut app = app();
    let ids = [type_layer(&mut app, 80, first), type_layer(&mut app, 200, second)];
    app.run("layer.select", json!({"layer": ids[0].0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": ids[1].0, "mode": "add"})).unwrap();
    (app, ids)
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1400.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn languages(app: &PhotocraftApp, id: LayerId) -> Vec<Option<String>> {
    let text = super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    text.char_runs().into_iter().map(|r| r.style.language).collect()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn shown(h: &Harness<'static, Box<PhotocraftApp>>) -> String {
    h.get_by_role_and_label(Role::ComboBox, SELECT).value().unwrap_or_default()
}

fn pick(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, SELECT).click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    h.run();
}

#[test]
fn the_select_sits_below_the_opentype_row_and_lists_languages_alphabetically() {
    let (app, _) = two_layers(None, None);
    let mut h = harness(app);
    let select = h.get_by_role_and_label(Role::ComboBox, SELECT).rect();
    let opentype = h.get_by_label("Fractions").rect();
    assert!(select.top() >= opentype.bottom(), "the Language select {select:?} is below the OpenType row {opentype:?}");
    h.get_by_role_and_label(Role::ComboBox, SELECT).click();
    h.run();
    let names: Vec<String> = h.query_all_by_role(Role::ListBoxOption).filter_map(|n| n.accesskit_node().label()).collect();
    assert!(names.len() > 1, "the select lists languages: {names:?}");
    let mut sorted = names.clone();
    sorted.sort_by_key(|name| name.to_lowercase());
    assert_eq!(names, sorted, "the languages are in alphabetical order");
}

#[test]
fn a_pick_sets_the_language_of_every_selected_layer_in_one_history_step() {
    let (app, ids) = two_layers(None, Some("fr"));
    let steps = history(&app);
    let mut h = harness(app);
    let was = shown(&h);
    pick(&mut h, "German");
    for id in ids {
        let after = languages(h.state(), id);
        assert!(after.iter().all(|l| l.as_deref() == Some("de-DE")), "every run of layer {id:?} takes the pick: {after:?}");
    }
    assert_eq!(history(h.state()), steps + 1, "one history step");
    assert_ne!(shown(&h), was, "the select shows the picked language");
    assert_eq!(shown(&h), "German");
}

#[test]
fn the_select_shows_the_shared_language_and_mixed_where_the_layers_differ() {
    let same = harness(two_layers(Some("fr"), Some("fr")).0);
    assert_eq!(shown(&same), "French", "both layers' language");
    // The select draws its mixed word on the face; the accessibility value of a mixed select names no entry.
    let mixed = shown(&harness(two_layers(Some("fr"), Some("it")).0));
    assert!(!mixed.contains("French") && !mixed.contains("Italian"), "the layers' languages differ: {mixed:?}");
    let unset = shown(&harness(two_layers(None, None).0));
    assert_ne!(unset, mixed, "layers that set no language agree");
    let partly = shown(&harness(two_layers(None, Some("it")).0));
    assert_eq!(partly, mixed, "a layer with no language and one with a language differ");
}

#[test]
fn without_a_type_layer_a_pick_sets_the_tool_option_without_a_history_step() {
    let app = app();
    let steps = history(&app);
    let mut h = harness(app);
    pick(&mut h, "Catalan");
    assert_eq!(h.state().ui.tool_options.type_style_defaults.get("language"), Some(&Value::from("ca")), "the Type tool's language option");
    assert_eq!(history(h.state()), steps, "no history step");
    assert_eq!(shown(&h), "Catalan", "the select shows the tool's option");
}

/// The primary subtag of a BCP 47 tag or an interface language code (`de` of `de-CH-1901`).
fn primary(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

/// A Type tool click on an empty spot of the canvas with the interface in `lang`; the id of the text it starts.
fn click_new_text(app: &mut PhotocraftApp, lang: Lang) -> LayerId {
    app.ui.extras.rulers = false;
    with_language(lang, || {
        tool_event(app, ToolEvent::Down { x: 300.0, y: 150.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(app, ToolEvent::Up { x: 300.0, y: 150.0 }, Modifiers::NONE);
    });
    LayerId(app.ui.text_edit.as_ref().expect("the click starts new text").layer)
}

#[test]
fn the_list_has_the_reference_applications_59_languages() {
    let entries = super::super::values::language_entries();
    assert_eq!(entries.len(), 59, "the reference application lists 59 languages");
    let tags: std::collections::HashSet<&str> = entries.iter().map(|(tag, _)| tag.as_str()).collect();
    let names: std::collections::HashSet<&str> = entries.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!((tags.len(), names.len()), (59, 59), "no language is listed twice: {entries:?}");
    for variants in ["de", "en"] {
        let n = entries.iter().filter(|(tag, _)| primary(tag) == variants).count();
        assert!(n > 2, "several {variants} variants: {entries:?}");
    }
    assert_eq!(entries.first().map(|(_, name)| name.as_str()), Some("Arabic"), "from Arabic");
    assert_eq!(entries.last().map(|(_, name)| name.as_str()), Some("Vietnamese"), "to Vietnamese");
}

#[test]
fn new_text_takes_the_interface_languages_language_and_a_layer_without_one_keeps_none() {
    for lang in [Lang::EN, fixture_lang("de", ""), fixture_lang("fr", ""), fixture_lang("ja", "")] {
        let code = lang.code();
        let mut app = app();
        let existing = type_layer(&mut app, 500, None);
        let made = click_new_text(&mut app, lang);
        assert_ne!(made, existing, "{code}: the click starts a new layer");
        let new = languages(&app, made);
        assert!(
            !new.is_empty() && new.iter().all(|l| l.as_deref().is_some_and(|tag| primary(tag).eq_ignore_ascii_case(primary(code)))),
            "{code}: the new text is in the interface's language: {new:?}"
        );
        assert!(languages(&app, existing).iter().all(Option::is_none), "{code}: the layer that set no language still sets none");
    }
}

#[test]
fn the_tools_own_language_wins_over_the_interface_language() {
    let mut app = app();
    crate::type_tool::apply_defaults(&mut app, &json!({"language": "ca"}));
    let made = click_new_text(&mut app, fixture_lang("de", ""));
    assert!(languages(&app, made).iter().all(|l| l.as_deref() == Some("ca")), "the tool's Catalan, not German");
}

#[test]
fn the_interface_language_reads_as_its_listed_variant() {
    use super::super::values::locale_language;
    for (code, tag) in [("en", "en-US"), ("de", "de-DE"), ("pt-br", "pt-BR"), ("zh-hant", "zh-Hant"), ("sr-latn", "sr"), ("nb", "nb")] {
        assert_eq!(locale_language(code), Some(tag), "{code}");
    }
    assert_eq!(locale_language("az"), None, "a language the list does not have");
}

#[test]
fn without_a_type_layer_the_select_shows_the_interface_language() {
    let _english = crate::i18n::language_scope(Lang::EN);
    let h = harness(app());
    assert_eq!(shown(&h), "English (US)", "new text's language");
}
