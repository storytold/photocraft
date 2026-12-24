//! #25898: the see-all row of the Preferences search opens a results panel with every match and its description. A
//! pick there shows the setting's page with the search cleared and changes no value, by pointer, by keyboard and
//! through the window's `results` and `result` fields.

use craft::ui::dialog::StackDialog as _;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use super::search_suggestion_keys_tests::search_field;
use super::shortcut_capture_tests::tap;
use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

/// The window on a fresh app, open on General, with `text` typed into its search field.
fn searching(text: &str) -> App {
    let mut h = opened(800.0, "auto");
    search(&mut h, text);
    h
}

/// The window on a fresh app of the given height, whose saved interface language is `language`.
fn opened(height: f32, language: &'static str) -> App {
    let mut h = Harness::builder().with_size(vec2(1280.0, height)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"path": "interface.language", "value": language})).unwrap();
        super::open_preferences(&mut app, "general");
        app
    });
    h.run_steps(4);
    h
}

fn search(h: &mut App, text: &str) {
    search_field(h).click();
    h.run_steps(2);
    search_field(h).type_text(text);
    h.run_steps(3);
}

/// The results panel for `text`, opened by Enter on the see-all row.
fn results(text: &str) -> App {
    let mut h = searching(text);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(4);
    h
}

/// What a control client reads of the window.
fn fields(h: &App) -> Value {
    h.state().framework.dialogs.get::<super::dialogs::PrefsDialog>().expect("Preferences is open").json_fields().expect("its fields")
}

fn set(h: &mut App, field: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let id = craft::ui::dialog::dialog_id("photocraft.preferences");
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value);
    h.run_steps(4);
    set
}

fn panel(h: &App, text: &str) -> bool {
    h.query_all_by_label(&format!("Results for \"{text}\"")).next().is_some()
}

/// The panel's row of the setting `label`.
fn row<'h>(h: &'h App, label: &str) -> Node<'h> {
    let mut rows = h.query_all_by_role(Role::ListItem).chain(h.query_all_by_role(Role::ListBoxOption));
    rows.find(|row| row.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("a result named {label}"))
}

/// That a pick of `result` in the window that read `before` shows its page and nothing else.
fn assert_picked(h: &App, before: &Value, result: &Value) {
    let after = fields(h);
    assert!(super::window_open(h.state()), "the window stays open");
    assert_eq!(after["page"], result["page"], "the setting's page shows");
    assert_ne!(after["page"], before["page"]);
    assert_eq!(after["search"], json!(""), "the search clears");
    assert_eq!(after["values"], before["values"], "no value changes");
    let label = result["label"].as_str().unwrap();
    assert!(h.query_all_by_label(label).next().is_some(), "{label} is on the page shown");
}

#[test]
fn the_see_all_row_opens_every_match_with_its_description() {
    let h = results("a");
    assert!(panel(&h, "a"), "the results panel shows");
    assert!(h.query_by_label("a - see all results").is_none(), "the suggestion list closes");
    let listed = fields(&h)["results"].as_array().cloned().unwrap();
    assert!(listed.len() > craft::ui::patterns::preferences::SUGGESTIONS_MOST, "every match, not only the suggested ones: {}", listed.len());
    let first = listed[0]["label"].as_str().unwrap();
    row(&h, first);
}

#[test]
fn a_general_setting_shows_what_it_does_under_its_label() {
    let h = results("home screen");
    let listed = fields(&h)["results"][0].clone();
    let description = listed["description"].as_str().expect("the setting has a description");
    let shown = row(&h, listed["label"].as_str().unwrap());
    let says = |node: &Node<'_>| {
        let node = node.accesskit_node();
        [node.label(), node.value(), node.description()].into_iter().flatten().any(|text| text.contains(description))
    };
    assert!(says(&shown) || shown.children_recursive().any(|child| says(&child)), "{description:?} belongs to the result");
}

#[test]
fn every_general_setting_found_says_what_it_does() {
    let mut h = searching("");
    for text in ["interpolation", "new layer when brushing", "updates", "transform"] {
        set(&mut h, "search", json!(text)).expect("search is a field");
        let found = fields(&h)["results"].as_array().cloned().unwrap();
        let general: Vec<_> = found.iter().filter(|result| result["page"] == json!("general")).collect();
        assert!(!general.is_empty(), "{text} is on General: {found:?}");
        assert!(general.iter().all(|result| result["description"].is_string()), "{general:?}");
    }
}

/// The window previews the draft's language before Apply, while its search keeps the rules of the app's: Czech sorts
/// `ch` after `h`, so "Check…" comes after "Create…". The previewed English labels are the same in every build.
#[test]
fn the_fields_list_what_the_panel_lists_while_another_language_previews() {
    if !crate::i18n::needs_catalogs() {
        return;
    }
    // The panel builds only the rows in view, so the window is tall enough for all of them.
    let mut h = opened(40_000.0, "cs");
    assert!(super::dialogs::set_draft(h.state_mut(), "interface.language", craft::ui::patterns::preferences::PrefValue::Choice("en".into())));
    h.run_steps(4);
    search(&mut h, "c");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(4);
    let listed = fields(&h)["results"].as_array().cloned().unwrap();
    let listed: Vec<_> = listed.iter().map(|result| result["label"].as_str().unwrap().to_string()).collect();
    let lists: Vec<Vec<String>> = h
        .query_all_by_role(Role::List)
        .chain(h.query_all_by_role(Role::ListBox))
        .map(|list| {
            let rows = list.children_recursive().filter(|row| matches!(row.accesskit_node().role(), Role::ListItem | Role::ListBoxOption));
            rows.filter_map(|row| row.accesskit_node().label()).collect()
        })
        .collect();
    let place = |start: &str| listed.iter().position(|label| label.starts_with(start)).unwrap_or_else(|| panic!("{start} in {listed:?}"));
    assert!(place("Check") > place("Create"), "in the app's order: {listed:?}");
    assert!(lists.contains(&listed), "{listed:?} is what the panel lists: {lists:?}");
}

#[test]
fn a_click_on_a_result_shows_its_page() {
    let mut h = results("grid");
    let before = fields(&h);
    let result = before["results"][0].clone();
    row(&h, result["label"].as_str().unwrap()).click();
    h.run_steps(4);
    assert!(!panel(&h, "grid"), "the pick closes the panel");
    assert_picked(&h, &before, &result);
}

#[test]
fn the_keyboard_picks_a_result() {
    let mut h = results("grid");
    let before = fields(&h);
    let result = before["results"][1].clone();
    tap(&mut h, Key::ArrowDown, Modifiers::NONE);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(4);
    assert!(!panel(&h, "grid"), "the pick closes the panel");
    assert_picked(&h, &before, &result);
}

#[test]
fn a_control_client_reads_the_results_and_picks_one() {
    let mut h = searching("");
    assert_eq!(fields(&h)["results"], json!([]), "no search, no results");
    set(&mut h, "search", json!("grid")).expect("search is a field");
    let before = fields(&h);
    let result = before["results"].as_array().and_then(|all| all.last()).cloned().expect("grid matches settings");
    let refused = set(&mut h, "result", json!("general.noSuchSetting")).expect_err("only a listed result can be picked");
    assert!(refused.contains("general.noSuchSetting"), "{refused}");
    assert_eq!(fields(&h), before, "a refused pick changes nothing");
    set(&mut h, "result", result["key"].clone()).expect("a listed result");
    assert_picked(&h, &before, &result);
}

/// Cursors and AI Integrations draw their own rows; the search knows them as it knows every other page's.
#[test]
fn the_settings_of_the_pages_the_app_draws_are_results_too() {
    let cursors = super::custom_rows::cursors_settings().len();
    let mut h = results("brush tip outline");
    let before = fields(&h);
    let result = before["results"][0].clone();
    assert_eq!(result["key"], json!("cursors.brushTipOutline"), "{result}");
    row(&h, "Brush Tip Outline").click();
    h.run_steps(4);
    assert_picked(&h, &before, &result);

    set(&mut h, "search", json!("control port")).expect("search is a field");
    assert_eq!(fields(&h)["results"][0]["page"], json!("integrations"));

    // Every setting listed for Cursors is on the page, under its label.
    set(&mut h, "search", json!("")).expect("search is a field");
    set(&mut h, "page", json!("cursors")).expect("page is a field");
    let mut listed = std::collections::BTreeSet::new();
    for word in ["cursor", "brush", "crosshair"] {
        set(&mut h, "search", json!(word)).expect("search is a field");
        for found in fields(&h)["results"].as_array().unwrap().iter().filter(|found| found["page"] == json!("cursors")) {
            let label = found["label"].as_str().unwrap();
            assert!(h.query_all_by_label(label).next().is_some(), "{label} is on the Cursors page");
            listed.insert(found["key"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(listed.len(), cursors, "every setting is found: {listed:?}");
}
