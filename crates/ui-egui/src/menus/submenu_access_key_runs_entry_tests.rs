//! #20022: with a menu opened from the keyboard, an entry's underlined letter runs that entry and never picks a tool
//! behind the menu: Alt+L, N, B runs Layer > New > Background from Layer, Alt+L, D opens Duplicate Layer, and a letter
//! no enabled row of the open level holds (a greyed entry's) leaves the menu open and the tool as it was.

use craft::host::target::Os;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document whose only layer is a plain layer (no Background), the Move tool active, the in-window bar on Windows.
/// `two_selected` adds a second layer and selects both, which greys Background from Layer.
fn harness(two_selected: bool) -> Result<H, String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48}))?;
    app.run("layer.new.layerFromBackground", json!({}))?;
    if two_selected {
        let first = app.session.active().and_then(|d| d.active_layer).ok_or("the document has an active layer")?;
        app.run("layer.new.layer", json!({}))?;
        app.run("layer.select", json!({"layer": first.0, "mode": "add"}))?;
    }
    app.ui.tool = Tool::Move;
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    let mut h = app_harness(app);
    h.run_steps(4);
    Ok(h)
}

/// Alt+`key` as a keyboard sends it: Alt down, the letter's press and release with Alt held, Alt up.
fn alt(h: &mut H, key: Key) {
    h.input_mut().events.extend([
        Event::ModifiersChanged(Modifiers::ALT),
        Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::ALT },
        Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::ALT },
    ]);
    h.run_steps(2);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
}

/// A plain letter as a keyboard sends it: the press with the text it types in one frame, the release in the next.
fn letter(h: &mut H, key: Key, typed: &str) {
    h.input_mut()
        .events
        .extend([Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: Modifiers::NONE }, Event::Text(typed.into())]);
    h.run_steps(1);
    h.event(Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(6);
}

fn history(h: &H) -> Vec<String> {
    h.state().session.active().map(|d| d.history.entries().to_vec()).unwrap_or_default()
}

fn layer_count(h: &H) -> usize {
    h.state().session.active().map_or(0, |d| d.doc.layers.len())
}

fn has_background(h: &H) -> bool {
    h.state().session.active().is_some_and(|d| d.doc.layers.iter().any(|l| d.doc.is_background(l.id)))
}

/// The access keys the rows of the open menus show.
fn shown_keys(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::MenuItem).filter_map(|n| n.accesskit_node().data().access_key().map(str::to_ascii_uppercase)).collect()
}

/// Alt+L, then Layer > New's own letter: the New submenu with Background from Layer on screen.
fn open_layer_new(h: &mut H) -> Result<(), String> {
    alt(h, Key::L);
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Alt+L opens Layer");
    let new = h.query_by_label("New").ok_or("Layer contains New")?;
    assert_eq!(new.accesskit_node().data().access_key(), Some("N"), "New is reached with N");
    letter(h, Key::N, "n");
    let row = h.query_by_label("Background from Layer").ok_or("N opens Layer > New")?;
    assert_eq!(row.accesskit_node().data().access_key(), Some("B"), "Background from Layer is reached with B");
    Ok(())
}

#[test]
fn alt_l_n_b_runs_background_from_layer_and_closes_the_menu() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").ok_or("English is a language")?);
    let mut h = harness(false)?;
    assert!(!has_background(&h), "the document starts without a Background");
    let before = history(&h);
    open_layer_new(&mut h)?;
    letter(&mut h, Key::B, "b");
    assert!(has_background(&h), "B made the layer the Background");
    assert_eq!(history(&h).len(), before.len() + 1, "one history state");
    assert_eq!(history(&h).last().map(String::as_str), Some("Convert to Background"));
    assert!(!craft::ui::menu::bar::is_open(&h.ctx), "the menu closes");
    assert_eq!(h.state().ui.tool, Tool::Move, "B picked no tool");
    Ok(())
}

#[test]
fn a_greyed_entrys_letter_does_nothing_and_leaves_the_menu_open() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").ok_or("English is a language")?);
    let mut h = harness(true)?;
    let (before, layers) = (history(&h), layer_count(&h));
    open_layer_new(&mut h)?;
    letter(&mut h, Key::B, "b");
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "the menu stays open");
    assert!(h.query_by_label("Background from Layer").is_some(), "still on the New submenu");
    assert_eq!(h.state().ui.tool, Tool::Move, "B picked no tool behind the menu");
    assert_eq!(history(&h), before, "the document is unchanged");
    assert_eq!(layer_count(&h), layers);
    assert!(!has_background(&h));
    Ok(())
}

#[test]
fn a_first_level_letter_runs_its_entry() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").ok_or("English is a language")?);
    let mut h = harness(false)?;
    alt(&mut h, Key::L);
    let duplicate = h.query_by_label("Duplicate Layer…").ok_or("Layer contains Duplicate Layer…")?;
    assert_eq!(duplicate.accesskit_node().data().access_key(), Some("D"));
    letter(&mut h, Key::D, "d");
    assert!(h.state().dialog_open(), "D opens the Duplicate Layer dialog");
    assert!(!craft::ui::menu::bar::is_open(&h.ctx), "the menu closes");
    assert_eq!(h.state().ui.tool, Tool::Move);
    Ok(())
}

#[test]
fn a_tool_letter_no_row_holds_picks_no_tool_while_the_menu_is_open() -> Result<(), String> {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::from_code("en").ok_or("English is a language")?);
    let mut h = harness(false)?;
    alt(&mut h, Key::L);
    let held = shown_keys(&h);
    // A tool letter that neither a row of Layer nor a menu title holds.
    let (key, typed, tool) = [
        (Key::B, "b", Tool::Brush),
        (Key::E, "e", Tool::Eraser),
        (Key::Y, "y", Tool::HistoryBrush),
        (Key::W, "w", Tool::QuickSelection),
        (Key::U, "u", Tool::Rectangle),
    ]
    .into_iter()
    .find(|(_, typed, _)| !held.contains(&typed.to_ascii_uppercase()))
    .ok_or("a tool letter is free in Layer")?;
    letter(&mut h, key, typed);
    assert_ne!(h.state().ui.tool, tool, "{typed} picked no tool behind the menu");
    assert_eq!(h.state().ui.tool, Tool::Move, "{typed}: the tool stays");
    Ok(())
}
