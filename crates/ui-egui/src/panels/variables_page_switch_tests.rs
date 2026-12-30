//! #26727: the Variables dialog switches pages with a list that shows each page's keys, with Ctrl+1 / Ctrl+2 (Cmd on
//! macOS) while it is the top dialog, and with Prev and Next.

use craft::ui::dialog::StandardPrompt;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use super::{Page, VariablesDialog};
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with a document that defines no variables and the Variables dialog open on Define.
fn opened() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.session.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    app.sync_views();
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "image.variables.define", json!({})).unwrap();
    h.run_steps(4);
    h
}

fn page(h: &H) -> Page {
    h.state().framework.dialogs.get::<VariablesDialog>().expect("the Variables dialog is open").state.page
}

fn key(h: &mut H, chord: &str) {
    let keys = crate::shortcuts::parse(chord).expect("a chord");
    tap(h, keys.logical_key, keys.modifiers);
}

/// Presses and releases of `chords` that all arrive in one input pass, each with its modifiers up again after it.
fn keys_in_one_pass(h: &mut H, chords: &[&str]) {
    for chord in chords {
        let keys = crate::shortcuts::parse(chord).expect("a chord");
        let (key, mut modifiers) = (keys.logical_key, keys.modifiers);
        modifiers.mac_cmd = modifiers.command && cfg!(target_os = "macos");
        modifiers.ctrl |= modifiers.command && !cfg!(target_os = "macos");
        h.input_mut().events.extend([
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        ]);
    }
    h.run_steps(3);
}

fn click(h: &mut H, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).click();
    h.run_steps(4);
}

/// Whether the Data Sets page's body shows: with no variables it says to define one first.
fn data_sets_body(h: &H) -> bool {
    h.query_by_label_contains("Define at least one variable first").is_some()
}

/// The app with the dialog open on `page`, holding two variables and a data set that has a value for only one.
fn opened_with_an_incomplete_set(page: &str) -> H {
    let mut h = opened();
    let layer = h.state().session.active().unwrap().doc.layers[0].id.0;
    let state = serde_json::from_value(json!({
        "page": page, "cur": 0,
        "defs": [
            {"name": "Title", "layer": layer, "type": "textReplacement"},
            {"name": "Badge", "layer": layer, "type": "visibility"}
        ],
        "dataSets": [{"name": "First", "values": [{"variable": "Title", "kind": "text", "value": "Alpha"}]}]
    }))
    .expect("dialog state");
    dialog(&mut h).state = state;
    h.run_steps(4);
    h
}

fn dialog(h: &mut H) -> &mut VariablesDialog {
    h.state_mut().framework.dialogs.get_mut::<VariablesDialog>().expect("the Variables dialog is open")
}

fn values_table(h: &H) -> bool {
    h.query_by_role_and_label(Role::Table, "Data Set Values").is_some()
}

#[test]
fn the_page_list_names_both_pages_in_order_with_their_keys() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    let list = h.get_by_role_and_label(Role::ComboBox, "Page");
    assert_eq!(list.accesskit_node().value().as_deref(), Some("Define"), "the closed list shows the page without its keys");
    click(&mut h, Role::ComboBox, "Page");
    let row = |name: &str, keys: &str| {
        // A row's name carries the keys as a screen reader says them, which on macOS is not the glyphs it shows.
        let keys = craft::keymap::Chord::parse(keys).expect("a chord").spoken(craft::keymap::Platform::current());
        let shows = |label: String| label.starts_with(name) && label.contains(&keys);
        h.query_all_by_role(Role::ListBoxOption)
            .find(|row| row.accesskit_node().label().is_some_and(shows))
            .unwrap_or_else(|| panic!("no {name} row that shows {keys}"))
    };
    assert!(row("Define", "Cmd+1").rect().bottom() <= row("Data Sets", "Cmd+2").rect().top(), "Define comes first");

    row("Data Sets", "Cmd+2").click();
    h.run_steps(4);
    assert_eq!(page(&h), Page::DataSets, "a pick shows the page");
}

#[test]
fn the_page_keys_switch_pages_and_reach_nothing_else() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    h.state_mut().ui.views[0].zoom = 0.1;
    let ran = h.state().session.journal.len();

    // No variables are defined: the menu's Data Sets… is greyed, the keys still show the page.
    key(&mut h, "Cmd+2");
    assert_eq!(page(&h), Page::DataSets);
    assert!(data_sets_body(&h), "the body follows the page");
    key(&mut h, "Cmd+2");
    assert_eq!(page(&h), Page::DataSets, "the keys of the page that shows keep it");
    key(&mut h, "Cmd+1");
    assert_eq!(page(&h), Page::Define);
    assert!(!data_sets_body(&h));
    assert_eq!(h.state().ui.views[0].zoom, 0.1, "View > 100% shares Cmd+1 and did not run");
    assert_eq!(h.state().session.journal.len(), ran, "no command ran");

    // Only the plain chord is a page key: with Shift or Alt also held it is another key.
    for extra in ["Shift+Cmd+2", "Alt+Cmd+2"] {
        key(&mut h, extra);
        assert_eq!(page(&h), Page::Define, "{extra} is not a page key");
    }

    // The same when the modifiers are up again before the pass that reads the press.
    for extra in ["Shift+Cmd+2", "Alt+Cmd+2"] {
        keys_in_one_pass(&mut h, &[extra]);
        assert_eq!(page(&h), Page::Define, "{extra}, released within the pass, is not a page key");
    }

    // Several page keys in one pass: the last one pressed shows its page.
    keys_in_one_pass(&mut h, &["Cmd+1", "Cmd+2"]);
    assert_eq!(page(&h), Page::DataSets, "the last page key pressed wins");
    keys_in_one_pass(&mut h, &["Cmd+2", "Cmd+1"]);
    assert_eq!(page(&h), Page::Define, "in the other order too");
    assert_eq!(h.state().ui.views[0].zoom, 0.1, "no press was left for View > 100%");
    assert_eq!(h.state().session.journal.len(), ran, "no command ran");

    // A dialog over this one keeps the keys from it.
    let over = h.state_mut().framework.dialogs.open(StandardPrompt::custom("Over the Variables dialog"));
    h.run_steps(4);
    key(&mut h, "Cmd+2");
    assert_eq!(page(&h), Page::Define);
    h.state_mut().framework.dialogs.close_by_id(over);
    h.run_steps(4);

    // The control: with the dialog closed the same keys are the view's again.
    let id = h.state().top_dialog().expect("the Variables dialog is on top");
    h.state_mut().framework.dialogs.close_by_id(id);
    h.run_steps(4);
    key(&mut h, "Cmd+1");
    assert!(h.state().ui.views[0].zoom > 0.1, "Cmd+1 zooms once the dialog is closed");
}

#[test]
fn escape_in_the_open_page_list_puts_the_page_back() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    click(&mut h, Role::ComboBox, "Page");
    tap(&mut h, egui::Key::ArrowDown, egui::Modifiers::NONE);
    assert!(data_sets_body(&h), "the row the keys reach is previewed");
    tap(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(h.state().framework.dialogs.is_open::<VariablesDialog>(), "Escape closed the list, not the dialog");
    assert_eq!(page(&h), Page::Define, "Escape puts the page back");
    assert!(!data_sets_body(&h), "the body follows");
}

#[test]
fn a_page_the_open_list_only_proposes_changes_nothing_that_is_saved() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // From Define: showing Data Sets for real gives every set a value per variable; a look at it must not.
    let mut h = opened_with_an_incomplete_set("define");
    let saved = dialog(&mut h).state.params();
    click(&mut h, Role::ComboBox, "Page");
    tap(&mut h, egui::Key::ArrowDown, egui::Modifiers::NONE);
    assert!(values_table(&h), "the row the keys reach is previewed");
    tap(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!values_table(&h), "Escape puts the page back");
    assert_eq!(dialog(&mut h).state.params(), saved, "the look at Data Sets left the data sets as they were");
    click(&mut h, Role::Button, "OK");
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(super::VariablesState::from_doc(doc, Page::Define).params(), saved, "OK saves the sparse set as it was");

    // The control: a pick is a visit, and fills the set in.
    let mut h = opened_with_an_incomplete_set("define");
    click(&mut h, Role::ComboBox, "Page");
    tap(&mut h, egui::Key::ArrowDown, egui::Modifiers::NONE);
    tap(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(page(&h), Page::DataSets);
    assert_ne!(dialog(&mut h).state.params(), saved, "a visit gives the set its missing value");

    // From Data Sets: a look at Define keeps the table's order, which a visit to Data Sets would start over.
    let direction = |h: &H| h.get_by_role_and_label(Role::ColumnHeader, "Name").accesskit_node().sort_direction();
    let first = direction(&h);
    click(&mut h, Role::ColumnHeader, "Name");
    let turned = direction(&h);
    assert_ne!(turned, first, "a click on the header turns the order");
    click(&mut h, Role::ComboBox, "Page");
    tap(&mut h, egui::Key::ArrowUp, egui::Modifiers::NONE);
    assert!(!values_table(&h), "Define is previewed");
    tap(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
    assert_eq!(page(&h), Page::DataSets);
    assert_eq!(direction(&h), turned, "the look at Define kept the order");
}

#[test]
fn a_page_key_keeps_the_text_typed_before_it_in_the_same_pass() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened_with_an_incomplete_set("dataSets");
    click(&mut h, Role::ListItem, "Title, Text Replacement");
    click(&mut h, Role::TextInput, "Title");
    h.input_mut().events.push(egui::Event::Text("Zulu".into()));
    keys_in_one_pass(&mut h, &["Cmd+1"]);
    assert_eq!(page(&h), Page::Define, "the page key shows its page");
    let title = dialog(&mut h).state.params()["dataSets"][0]["values"][0]["value"].clone();
    assert!(title.as_str().is_some_and(|text| text.contains("Zulu")), "the text typed before the key was written: {title}");
    key(&mut h, "Cmd+2");
    let title = h.get_by_role_and_label(Role::TextInput, "Title").accesskit_node().value().unwrap_or_default();
    assert!(title.contains("Zulu"), "the replacement text was written: {title}");

    key(&mut h, "Cmd+1");
    h.query_all_by_role(Role::TextInput)
        .find(|field| field.accesskit_node().value().as_deref() == Some("Title"))
        .expect("the Title variable's name field")
        .click();
    h.run_steps(4);
    h.input_mut().events.push(egui::Event::Text("Edited".into()));
    keys_in_one_pass(&mut h, &["Cmd+2"]);
    assert_eq!(page(&h), Page::DataSets, "the page key also works from Define");
    let name = &dialog(&mut h).state.defs[0].name;
    assert!(name.contains("Edited"), "the name typed before the key was written: {name}");
    key(&mut h, "Cmd+1");
    assert!(
        h.query_all_by_role(Role::TextInput).any(|field| field.accesskit_node().value().is_some_and(|value| value.contains("Edited"))),
        "the variable name was written"
    );
}

#[test]
fn the_open_page_list_keeps_the_page_keys_so_enter_picks_the_row_it_shows() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    click(&mut h, Role::ComboBox, "Page");
    tap(&mut h, egui::Key::ArrowDown, egui::Modifiers::NONE);
    assert!(data_sets_body(&h), "the row the keys reach is previewed");
    key(&mut h, "Cmd+1");
    assert!(data_sets_body(&h), "the open list has the keys: the body stays the row it shows");
    tap(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(h.state().framework.dialogs.is_open::<VariablesDialog>(), "Enter picked in the list, not OK");
    assert_eq!(page(&h), Page::DataSets, "Enter picks the row the list showed");
    assert!(data_sets_body(&h), "the body follows");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().value().as_deref(), Some("Data Sets"), "the list follows");
    key(&mut h, "Cmd+1");
    assert_eq!(page(&h), Page::Define, "the page keys work again once the list is closed");
}

#[test]
fn prev_and_next_show_the_other_page_from_both_pages() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    for name in ["Prev", "Next"] {
        let button = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(button.top() >= ok.bottom(), "{name} stands under OK");
        assert!(button.top() >= cancel.bottom(), "{name} stands under Cancel");
    }
    for name in ["Next", "Next", "Prev", "Prev"] {
        let before = page(&h);
        click(&mut h, Role::Button, name);
        assert_ne!(page(&h), before, "{name} leaves {before:?}");
        assert_eq!(data_sets_body(&h), page(&h) == Page::DataSets, "the body follows {name}");
        assert!(h.state().framework.dialogs.is_open::<VariablesDialog>(), "{name} keeps the dialog open");
    }
}

#[test]
fn the_automation_page_field_still_sets_the_page() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    let ctx = h.ctx.clone();
    let id = h.state().top_dialog().expect("the Variables dialog is on top");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "page", json!("dataSets")).unwrap();
    h.run_steps(4);
    assert_eq!(page(&h), Page::DataSets);
    assert!(data_sets_body(&h));
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().value().as_deref(), Some("Data Sets"), "the list follows");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "page", json!("define")).unwrap();
    h.run_steps(4);
    assert_eq!(page(&h), Page::Define);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().value().as_deref(), Some("Define"), "the list follows back");
}

#[test]
fn setting_the_automation_page_discards_an_open_preview() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    let ctx = h.ctx.clone();
    let id = h.state().top_dialog().expect("the Variables dialog is on top");
    let set = |h: &mut H, page: &str| h.state_mut().framework.dialogs.set_json_field(&ctx, id, "page", json!(page));
    for (field, label, arrow, current) in
        [("define", "Define", egui::Key::ArrowDown, Page::Define), ("dataSets", "Data Sets", egui::Key::ArrowUp, Page::DataSets)]
    {
        set(&mut h, field).unwrap();
        h.run_steps(4);
        click(&mut h, Role::ComboBox, "Page");
        tap(&mut h, arrow, egui::Modifiers::NONE);
        assert_eq!(data_sets_body(&h), current == Page::Define, "the other page is previewed");

        assert!(set(&mut h, "invalid").is_err());
        h.run_steps(4);
        assert_eq!(data_sets_body(&h), current == Page::Define, "a refused write keeps the preview");
        set(&mut h, field).unwrap();
        h.run_steps(4);
        assert_eq!(page(&h), current);
        assert_eq!(data_sets_body(&h), current == Page::DataSets, "the body follows the explicit page");
        assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().value().as_deref(), Some(label));
        assert!(h.query_all_by_role(Role::ListBoxOption).next().is_none(), "the stale list is closed");
    }

    click(&mut h, Role::ComboBox, "Page");
    tap(&mut h, egui::Key::ArrowUp, egui::Modifiers::NONE);
    tap(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(page(&h), Page::Define, "a new list can still commit a page");
}

#[test]
fn a_page_key_cancels_a_wheel_proposal_on_the_closed_list() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = opened();
    let at = h.get_by_role_and_label(Role::ComboBox, "Page").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    let wheel = |phase, lines| egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, lines),
        phase,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(wheel(egui::TouchPhase::Start, -1.0));
    h.run_steps(1);
    assert_eq!(dialog(&mut h).proposed, Some(Page::DataSets));
    assert_eq!(page(&h), Page::Define);
    key(&mut h, "Cmd+1");
    assert!(dialog(&mut h).proposed.is_none());
    h.event(wheel(egui::TouchPhase::End, 0.0));
    h.run_steps(4);
    assert_eq!(page(&h), Page::Define);
    assert!(!data_sets_body(&h));
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Page").accesskit_node().value().as_deref(), Some("Define"));
}
