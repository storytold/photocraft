//! #14447: Edit › Menus also hides and colours the items of the panels' flyout menus. The Menus tab's Menu For
//! dropdown switches between Application Menus and Panel Menus and keeps its choice between openings; Panel Menus
//! lists each panel's flyout by the panel's name, alphabetically. A hidden flyout item leaves that flyout, which then
//! ends with Show All Menu Items; a coloured one is tinted. `edit.menus` names a flyout item `panel:<panel>/<command>`.
//! The Layers flyout ignores the settings, as measured.

use craft::ui::menu::PanelRow;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::MenuCustomization;
use serde_json::json;

use super::shortcut_capture_tests::harness;
use super::shortcuts::press_ok;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const COLOR_SAMPLERS: &str = "Color Samplers";
const SHOW_ALL: &str = "Show All Menu Items";

/// The id Edit › Menus gives the first command row of `panel`'s own flyout.
fn first_item(app: &PhotocraftApp, panel: &str) -> String {
    let rows = (registry::entry(panel).expect("a registered panel").rows)(app);
    let command = rows.iter().find_map(panel_docking::panel_row_command).expect("a command row");
    MenuCustomization::panel_item_id(panel, &command.key())
}

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn is_hidden(row: &PanelRow) -> bool {
    match row {
        PanelRow::Hidden(_) => true,
        PanelRow::Keyed(_, row) | PanelRow::Tinted(_, row) => is_hidden(row),
        _ => false,
    }
}

fn is_tinted(row: &PanelRow) -> bool {
    match row {
        PanelRow::Tinted(..) => true,
        PanelRow::Keyed(_, row) | PanelRow::Hidden(row) => is_tinted(row),
        _ => false,
    }
}

#[test]
fn edit_menus_takes_panel_item_ids_and_refuses_malformed_ones() {
    let mut app = app();
    let item = first_item(&app, "info");
    let out = app.run("edit.menus", json!({"hide": [item], "color": {(item.clone()): "red"}})).expect("a panel item id is taken");
    assert!(out["hidden"].as_array().unwrap().iter().any(|id| id == item.as_str()), "the reply reports the hidden panel item: {out}");
    assert_eq!(out["colors"][&item], "red", "and its colour");
    // A command key may hold " > " (parameters): a panel item is never read as a submenu id.
    let odd = MenuCustomization::panel_item_id("swatches", "swatches.load {\"name\":\"a > b\"}");
    assert!(app.run("edit.menus", json!({"hide": [odd]})).is_ok(), "a panel item whose key holds \" > \" is taken");
    for bad in ["panel:", "panel:info", "panel:/info.x", "panel:info/"] {
        assert!(app.run("edit.menus", json!({"hide": [bad]})).is_err(), "{bad} names no panel item");
    }
    assert!(app.session.prefs().menus.hidden.iter().all(|id| !id.starts_with("panel:info/") || *id == item), "a refused call changed nothing");
    app.run("edit.menus", json!({"show": [item]})).unwrap();
    assert!(!app.session.prefs().menus.hidden.contains(&item), "show brings the item back");
}

#[test]
fn a_flyout_marks_its_hidden_and_coloured_items_and_the_layers_flyout_ignores_them() {
    let mut app = app();
    let info = first_item(&app, "info");
    let layers = first_item(&app, "layers");
    app.run("edit.menus", json!({"hide": [info, layers], "color": {(info.clone()): "blue", (layers.clone()): "red"}})).unwrap();
    app.run("prefs.set", json!({"path": "interface.showMenuColors", "value": true})).unwrap();
    let rows = panel_docking::customized_rows(&app, "info");
    assert!(rows.iter().any(is_hidden), "the hidden Info item is marked hidden");
    assert!(rows.iter().any(is_tinted), "and tinted with its colour");
    let rows = panel_docking::customized_rows(&app, "layers");
    assert!(!rows.iter().any(is_hidden) && !rows.iter().any(is_tinted), "the Layers flyout shows every row uncoloured, as measured");
    assert!(app.session.prefs().menus.hidden.contains(&layers), "while the setting stays stored");

    app.run("prefs.set", json!({"path": "interface.showMenuColors", "value": false})).unwrap();
    let rows = panel_docking::customized_rows(&app, "info");
    assert!(!rows.iter().any(is_tinted), "with Show Menu Colors off no row is tinted");
    assert!(rows.iter().any(is_hidden), "hiding does not depend on it");
}

/// The Character flyout's two greyed submenu rows have no command, yet Edit › Menus lists them under Character with
/// their old ids and hides them from the flyout.
#[test]
fn the_character_flyouts_greyed_submenus_stay_listed_and_hideable() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let rows = super::shortcuts::panel_menu_rows(&app, &ctx);
    let ids: Vec<String> = ["characterMenu.characterAlignment", "characterMenu.middleEasternFeatures"]
        .into_iter()
        .map(|key| MenuCustomization::panel_item_id("character", key))
        .collect();
    for (id, label) in ids.iter().zip(["Character Alignment", "Middle Eastern Features"]) {
        assert!(rows.iter().any(|r| r.command.id == *id && r.label.ends_with(label)), "{label} is listed as {id}");
    }
    app.run("edit.menus", json!({"hide": [ids[0].clone()]})).unwrap();
    let hidden = panel_docking::customized_rows(&app, "character").iter().filter(|row| is_hidden(row)).count();
    assert_eq!(hidden, 1, "the hidden submenu row is marked hidden, the other is not");
}

/// Under another interface language, the two greyed submenu rows carry their English name beside the label they show: the
/// tab's search finds them by both.
#[test]
fn the_character_flyouts_greyed_submenus_are_found_by_their_english_name() {
    const CATALOG: &str = "\tMiddle Eastern Features\tNahoestliche Funktionen\n\tCharacter Alignment\tZeichenausrichtung\n";
    let app = app();
    let ctx = app.ctx().clone();
    let german = crate::i18n::fixture_lang("de", CATALOG);
    let _german = crate::i18n::language_scope(german);
    let rows = super::shortcuts::panel_menu_rows(&app, &ctx);
    let id = MenuCustomization::panel_item_id("character", "characterMenu.middleEasternFeatures");
    let row = rows.iter().find(|row| row.command.id == id).expect("the row is listed");
    for text in ["Middle Eastern Features", "Nahoestliche Funktionen"] {
        let search = super::shortcuts::MenusSearch { text: text.to_string(), match_case: false };
        assert!(search.finds(row), "searching {text:?} finds the row labelled {:?}", row.label);
    }
}

/// A panel's name and its items follow the Turkish I in Turkish, and their English names are found too.
#[test]
fn panel_rows_are_found_by_the_rules_of_their_language_and_in_english() {
    const CATALOG: &str = "\tInfo\tBilgi\n\tCharacter Alignment\tKarakter Hizası\n";
    let app = app();
    let ctx = app.ctx().clone();
    let _turkish = crate::i18n::language_scope(crate::i18n::fixture_lang("tr", CATALOG));
    let rows = super::shortcuts::panel_menu_rows(&app, &ctx);
    let panel = first_item(&app, "info");
    let item = MenuCustomization::panel_item_id("character", "characterMenu.characterAlignment");
    let cases = [
        (&panel, "BİLGİ", true),
        (&panel, "bilgi", true),
        (&panel, "INFO", true),
        (&panel, "BILGI", false),
        (&item, "HİZASI", true),
        (&item, "ALIGNMENT", true),
        (&item, "HIZASI", false),
    ];
    for (id, text, listed) in cases {
        let row = rows.iter().find(|row| row.command.id == *id).expect("the row is listed");
        let search = super::shortcuts::MenusSearch { text: text.to_string(), match_case: false };
        assert_eq!(search.finds(row), listed, "searching {text:?}");
    }
}

fn click(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(8);
}

/// The labels of the open menu rows, top to bottom.
fn menu_labels(h: &AppHarness) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .into_iter()
        .flat_map(|role| {
            h.query_all_by_role(role).map(|n| (n.rect().center().y, n.accesskit_node().label().unwrap_or_default().to_string())).collect::<Vec<_>>()
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

fn open_info_menu(h: &mut AppHarness) {
    let at = h.get_by_role_and_label(Role::TabPanel, "Info").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, at);
}

#[test]
fn a_hidden_info_item_leaves_its_flyout_until_show_all_menu_items() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    let item = first_item(&app, "info");
    app.run("edit.menus", json!({"hide": [item]})).unwrap();
    let mut h = app_harness(app);

    open_info_menu(&mut h);
    let labels = menu_labels(&h);
    assert!(!labels.iter().any(|l| l == COLOR_SAMPLERS), "the hidden item is left out: {labels:?}");
    assert_eq!(labels.last().map(String::as_str), Some(SHOW_ALL), "the flyout ends with Show All Menu Items: {labels:?}");
    assert!(labels.iter().any(|l| l == "Close Tab Group"), "the dock's rows stay: {labels:?}");

    let at = h.get_by_role_and_label(Role::MenuItem, SHOW_ALL).rect().center();
    click(&mut h, at);
    let labels = menu_labels(&h);
    assert!(labels.iter().any(|l| l == COLOR_SAMPLERS), "Show All Menu Items shows the hidden item: {labels:?}");
    assert!(!labels.iter().any(|l| l == SHOW_ALL), "and goes itself: {labels:?}");
    assert!(h.state().session.prefs().menus.hidden.contains(&item), "the setting is unchanged");
}

fn open_menus(h: &mut AppHarness) {
    crate::prefs_ui::open_shortcuts(h.state_mut(), 1);
    h.run_steps(2);
}

fn pick_menu_for(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Menu For").click();
    h.run_steps(2);
    h.get_by_label(label).click();
    h.run_steps(2);
}

/// The top-level rows of the tree: the buttons that report an expanded state, top to bottom.
fn top_rows(h: &AppHarness) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = h
        .query_all_by_role(Role::Button)
        .filter(|n| n.accesskit_node().data().is_expanded().is_some())
        .map(|n| (n.rect().center().y, n.accesskit_node().label().unwrap_or_default().to_string()))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

#[test]
fn menu_for_lists_the_panel_flyouts_and_keeps_its_choice() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    open_menus(&mut h);
    assert!(top_rows(&h).iter().any(|t| t == "Edit"), "Application Menus is the first choice");
    pick_menu_for(&mut h, "Panel Menus");
    let tops = top_rows(&h);
    assert!(!tops.iter().any(|t| t == "Edit"), "Panel Menus lists no application menu: {tops:?}");
    for panel in ["Info", "Layers", "History"] {
        assert!(tops.iter().any(|t| t == panel), "{panel}'s flyout is listed: {tops:?}");
    }
    let mut sorted = tops.clone();
    sorted.sort_by_key(|t| t.to_lowercase());
    assert_eq!(tops, sorted, "by panel name, alphabetically");

    // Hiding Info › Color Samplers in the tree and OK store it under the panel item's id.
    let info = h.query_all_by_label("Info").find(|n| n.accesskit_node().role() == Role::Button && n.accesskit_node().data().is_expanded().is_some()).unwrap();
    info.click();
    h.run_steps(2);
    let line = h.query_all_by_label(COLOR_SAMPLERS).find(|n| n.accesskit_node().role() == Role::Button).expect("Color Samplers is listed under Info").rect();
    let eye = h
        .query_all_by_label("Visibility")
        .find(|n| (line.top()..=line.bottom()).contains(&n.rect().center().y))
        .expect("Color Samplers has a Visibility button");
    eye.click();
    h.run_steps(2);
    let ctx = h.ctx.clone();
    press_ok(h.state_mut(), &ctx);
    h.run_steps(2);
    let item = first_item(h.state(), "info");
    assert!(h.state().session.prefs().menus.hidden.contains(&item), "OK hid {item}");

    // Cancel keeps the choice too.
    open_menus(&mut h);
    assert!(!top_rows(&h).iter().any(|t| t == "Edit"), "the next opening starts on Panel Menus");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    open_menus(&mut h);
    assert!(top_rows(&h).iter().any(|t| t == "Info"), "a Cancel keeps the choice as well");
}
