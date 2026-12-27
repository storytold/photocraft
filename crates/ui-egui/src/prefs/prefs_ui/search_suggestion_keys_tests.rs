//! #18242: the suggestion list under Edit › Preferences' search field. Down and Up move its highlight and stop at the
//! first and the last row; Enter or a click on a setting closes the list and shows that setting's page, keeping the
//! typed text and every value; Enter on the no-results row changes nothing; at most seven settings, the ones whose
//! label starts with the text first, in alphabetical order. A control client picks the same way through the window's
//! `search` and `page` fields.

use craft::ui::dialog::StackDialog as _;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use super::shortcut_capture_tests::tap;
use crate::PhotocraftApp;

/// The window on a fresh app, open on General.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        super::open_preferences(&mut app, "general");
        app
    });
    h.run_steps(4);
    h
}

/// What a control client reads of the window: its values, page and search.
fn fields(h: &Harness<'_, Box<PhotocraftApp>>) -> Value {
    h.state().framework.dialogs.get::<super::dialogs::PrefsDialog>().expect("Preferences is open").json_fields().expect("its fields")
}

/// The search field. The framework names it twice (its own node and the editor's, which carries the placeholder): the
/// one with the placeholder is the field.
pub(super) fn search_field<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>) -> Node<'h> {
    let fields = move || h.query_all_by_label("Search settings");
    fields().find(|node| node.accesskit_node().placeholder().is_some()).or_else(|| fields().next()).expect("the search field")
}

/// Types `text` into the search field.
fn search(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    search_field(h).click();
    h.run_steps(2);
    search_field(h).type_text(text);
    h.run_steps(3);
}

/// The suggestion list's rows; none while it is closed.
fn options<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>) -> Vec<Node<'h>> {
    h.query_by_role_and_label(Role::ListBox, "Suggested settings").map(|list| list.query_all_by_role(Role::ListBoxOption).collect()).unwrap_or_default()
}

/// The names of the suggestion list's rows, in order, and the highlighted one.
fn rows(h: &Harness<'_, Box<PhotocraftApp>>) -> (Vec<String>, Option<String>) {
    let mut names = Vec::new();
    let mut highlighted = None;
    for option in options(h) {
        let name = option.accesskit_node().label().unwrap_or_default();
        if option.accesskit_node().is_selected() == Some(true) {
            highlighted = Some(name.clone());
        }
        names.push(name);
    }
    (names, highlighted)
}

fn listing(h: &Harness<'_, Box<PhotocraftApp>>, text: &str) -> bool {
    h.query_by_label(&format!("{text} - see all results")).is_some()
}

#[test]
fn down_and_up_move_the_highlight_and_stop_at_the_ends() {
    let mut h = harness();
    search(&mut h, "grid");
    let (names, highlighted) = rows(&h);
    assert_eq!(names.first().map(String::as_str), Some("grid - see all results"), "the see-all row leads: {names:?}");
    assert!(names.len() >= 3, "grid offers settings: {names:?}");
    assert_eq!(highlighted.as_deref(), Some("grid - see all results"), "the see-all row is highlighted when the list opens");
    tap(&mut h, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rows(&h).1.as_deref(), Some("grid - see all results"), "Up on the first row stays there");
    tap(&mut h, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rows(&h).1, names.get(1).cloned(), "Down moves the highlight one row");
    for _ in 0..names.len() + 2 {
        tap(&mut h, Key::ArrowDown, Modifiers::NONE);
    }
    assert_eq!(rows(&h).1, names.last().cloned(), "the highlight stops at the last row, with no wrap");
    for _ in 0..names.len() + 2 {
        tap(&mut h, Key::ArrowUp, Modifiers::NONE);
    }
    assert_eq!(rows(&h).1.as_deref(), Some("grid - see all results"), "and at the first row going up");
    assert!(super::window_open(h.state()), "the keys close nothing");
}

#[test]
fn enter_on_a_setting_shows_its_page_and_keeps_the_text_and_the_values() {
    let mut h = harness();
    let before = fields(&h);
    search(&mut h, "grid");
    tap(&mut h, Key::ArrowDown, Modifiers::NONE);
    let picked = rows(&h).1.expect("a setting is highlighted");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    let after = fields(&h);
    assert!(super::window_open(h.state()), "Enter on a suggestion picks it; it does not press OK");
    assert!(!listing(&h, "grid"), "the pick closes the list");
    assert_ne!(after["page"], before["page"], "the setting's page shows (General has no grid setting)");
    assert_eq!(after["search"], json!("grid"), "the typed text stays");
    assert_eq!(after["values"], before["values"], "no value changes");
    assert!(h.query_all_by_label(&picked).next().is_some(), "{picked} is on the page shown");
}

#[test]
fn a_click_on_a_setting_picks_it_as_enter_does() {
    let mut h = harness();
    let before = fields(&h);
    search(&mut h, "ruler");
    let (names, _) = rows(&h);
    let picked = names.get(1).cloned().expect("ruler offers a setting");
    options(&h).into_iter().find(|option| option.accesskit_node().label().as_deref() == Some(picked.as_str())).expect("the row").click();
    h.run_steps(4);
    let after = fields(&h);
    assert!(!listing(&h, "ruler"), "the click closes the list");
    assert_ne!(after["page"], before["page"], "the setting's page shows");
    assert_eq!(after["search"], json!("ruler"), "the typed text stays");
    assert_eq!(after["values"], before["values"], "no value changes");
}

#[test]
fn enter_on_the_no_results_row_changes_nothing() {
    let mut h = harness();
    search(&mut h, "zzqx");
    assert!(h.query_by_label("No results found for \"zzqx\"").is_some(), "the list says nothing matches");
    let before = fields(&h);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(super::window_open(h.state()), "the dialog stays open");
    assert_eq!(fields(&h), before, "nothing changes");
    assert!(h.query_by_label("No results found for \"zzqx\"").is_some(), "the list stays");
}

#[test]
fn at_most_seven_settings_starts_first_in_alphabetical_order() {
    let mut h = harness();
    search(&mut h, "a");
    let (names, _) = rows(&h);
    let settings = &names[1..];
    assert_eq!(settings.len(), 7, "\"a\" matches many settings; seven show: {settings:?}");
    let starts = |name: &String| name.to_lowercase().starts_with('a');
    let lead = settings.iter().take_while(|name| starts(name)).count();
    assert!(settings[lead..].iter().all(|name| !starts(name)), "the labels that start with the text come first: {settings:?}");
    let mut sorted = settings[..lead].to_vec();
    sorted.sort_by_key(|name| name.to_lowercase());
    assert_eq!(settings[..lead], sorted[..], "in alphabetical order");
}

#[test]
fn a_control_client_picks_through_the_search_and_page_fields() {
    let mut h = harness();
    let before = fields(&h);
    let ctx = h.ctx.clone();
    let id = craft::ui::dialog::dialog_id("photocraft.preferences");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "search", json!("grid")).expect("search is a field");
    h.run_steps(3);
    assert!(listing(&h, "grid"), "the typed search opens the list as typing does");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "page", json!("guidesGridAndSlices")).expect("page is a field");
    h.run_steps(3);
    let after = fields(&h);
    assert_eq!(after["page"], json!("guidesGridAndSlices"), "the page shows");
    assert_eq!(after["search"], json!("grid"), "the search stays");
    assert_eq!(after["values"], before["values"], "no value changes");
    assert!(!listing(&h, "grid"), "the pick closes the list");
}
