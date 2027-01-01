use craft::host::target::Os;
use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use super::items::{TRANSFORM_PATH, TRANSFORM_POINTS};
use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A two-layer document in a window that draws its own menu bar.
fn two_layers() -> AppHarness {
    two_layers_in(Session::new())
}

fn two_layers_in(session: Session) -> AppHarness {
    let ctx = egui::Context::default();
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
    let mut app = PhotocraftApp::with_context(ctx, session, Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    app_harness(app)
}

/// Opens the menu whose title `key` marks, as a keyboard sends Alt+letter: Alt goes down, the letter is pressed and
/// released, Alt comes up.
fn alt(h: &mut AppHarness, key: Key) {
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::ALT });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert!(craft::ui::menu::bar::is_open(&h.ctx), "Alt+{key:?} opens its menu");
}

/// The access key AccessKit gives the menu row labelled `label`: the letter the row underlines and runs on.
fn access_key(h: &AppHarness, label: &str) -> Option<String> {
    let row = h.query_all_by(|node| node.role() == Role::MenuItem && node.label().as_deref() == Some(label)).next();
    let row = row.unwrap_or_else(|| panic!("no menu row {label}"));
    row.accesskit_node().data().access_key().map(str::to_owned)
}

/// #15406: Layer › Link Layers takes Photoshop's K, Flatten Image F and the New Fill Layer submenu W, not the first
/// free letter of each label.
#[test]
fn layer_rows_take_photoshop_s_letters() {
    let mut h = two_layers();
    alt(&mut h, Key::L);
    assert_eq!(access_key(&h, "Link Layers").as_deref(), Some("K"), "Lin_k Layers");
    assert_eq!(access_key(&h, "Flatten Image").as_deref(), Some("F"), "_Flatten Image");
    assert_eq!(access_key(&h, "New Fill Layer").as_deref(), Some("W"), "Ne_w Fill Layer");
    assert_eq!(access_key(&h, "Smart Objects").as_deref(), Some("B"), "Smart O_bjects");
}

/// #15406: Image › Adjustments › Selective Color takes S and Shadows/Highlights H.
#[test]
fn adjustments_rows_take_photoshop_s_letters() {
    let mut h = two_layers();
    alt(&mut h, Key::I);
    let at = h.get_by(|node| node.role() == Role::MenuItem && node.label().as_deref() == Some("Adjustments")).rect().center();
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(4);
    assert_eq!(access_key(&h, "Selective Color…").as_deref(), Some("S"), "_Selective Color…");
    assert_eq!(access_key(&h, "Hue/Saturation…").as_deref(), Some("H"), "_Hue/Saturation…");
    assert_eq!(access_key(&h, "Shadows/Highlights…").as_deref(), Some("A"), "Sh_adows/Highlights…");
}

/// The rows of the open menu that contains `anchor`: each one's label and access key.
fn open_rows_with_anchor(h: &AppHarness, anchor: &str) -> Vec<(String, Option<String>)> {
    let roles = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio];
    let left = h.get_by(|node| node.role() == Role::MenuItem && node.label().as_deref() == Some(anchor)).rect().left();
    h.query_all_by(|node| roles.contains(&node.role()))
        .filter(|row| (row.rect().left() - left).abs() < 1.0)
        .map(|row| (row.accesskit_node().label().unwrap_or_default(), row.accesskit_node().data().access_key().map(str::to_owned)))
        .collect()
}

/// The rows of the Edit menu that is open: each one's label and access key.
fn open_rows(h: &AppHarness) -> Vec<(String, Option<String>)> {
    open_rows_with_anchor(h, "Transform")
}

/// Presses and releases the plain letter `key` with the text it types.
fn letter(h: &mut AppHarness, key: Key, typed: &str) {
    let press = |pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
    h.input_mut().events.extend([press(true), Event::Text(typed.into())]);
    h.run_steps(1);
    h.event(press(false));
    h.run_steps(6);
}

/// #27033: every Edit row that opens a submenu has a letter, and Transform's A opens Edit › Transform.
#[test]
fn every_edit_submenu_has_a_letter_and_a_opens_transform() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = two_layers();
    alt(&mut h, Key::E);
    for submenu in ["Paste Special", "Transform", "Purge", "Presets", "Preferences"] {
        assert!(access_key(&h, submenu).is_some(), "Edit › {submenu} has no letter: {:?}", open_rows(&h));
    }
    assert_eq!(access_key(&h, "Transform").as_deref(), Some("A"), "Tr_ansform");
    assert!(h.query_by_label("Skew").is_none(), "the submenu is closed");
    letter(&mut h, Key::A, "a");
    assert!(h.query_by_label("Skew").is_some(), "A opens Edit › Transform");
}

/// Draws a path and selects one of its anchors with Direct Selection, so that Edit › Transform is titled Transform Points.
fn select_an_anchor(app: &mut PhotocraftApp) {
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [40, 10], [40, 30], [10, 30]]}]}})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::DirectSelection;
    app.ui.selected_path = Some("Path 1".into());
    crate::canvas::testing::click(app, [40.0, 10.0], Modifiers::NONE);
    assert!(crate::vector_ui::free_transform_points(app), "one anchor is selected");
}

/// #27033: the submenu keeps its A while selected anchors title it Transform Points.
#[test]
fn a_opens_the_submenu_titled_transform_points_too() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = two_layers();
    select_an_anchor(h.state_mut());
    // Tall enough for the whole menu: the submenu of a row scrolled out of view closes again.
    h.set_size(egui::vec2(1440.0, 1400.0));
    h.run_steps(3);
    alt(&mut h, Key::E);
    assert_eq!(access_key(&h, TRANSFORM_POINTS).as_deref(), Some("A"), "Tr_ansform Points");
    assert!(h.query_by_label("Skew").is_none(), "the submenu is closed");
    letter(&mut h, Key::A, "a");
    assert!(h.query_by_label("Skew").is_some(), "A opens Edit › Transform Points");
}

/// #27033: no two rows of the Edit menu share a letter, also in a run with the legacy undo rows: Step Forward and Step
/// Backward take the place of Undo and Redo and want other letters than those.
#[test]
fn no_two_edit_rows_share_a_letter() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for legacy in [false, true] {
        let mut session = Session::new();
        session.prefs.edit(|prefs| prefs.use_legacy_undo_shortcuts = legacy);
        // The rows are chosen when a run starts.
        session.prefs.launch();
        let mut h = two_layers_in(session);
        // Tall enough for the whole menu: rows scrolled out of view have no place on screen.
        h.set_size(egui::vec2(1440.0, 1400.0));
        h.run_steps(3);
        alt(&mut h, Key::E);
        let rows = open_rows(&h);
        assert!(rows.len() > 30, "the whole Edit menu: {rows:?}");
        assert_eq!(rows.iter().any(|(label, _)| label == "Step Forward"), legacy, "the legacy undo rows: {rows:?}");
        let mut letters: Vec<&str> = rows.iter().filter_map(|(_, key)| key.as_deref()).collect();
        let held = letters.len();
        letters.sort_unstable();
        letters.dedup();
        assert_eq!(letters.len(), held, "legacy undo {legacy}: {rows:?}");
        for submenu in ["Paste Special", "Transform", "Purge", "Presets", "Preferences"] {
            assert!(rows.iter().any(|(label, key)| label == submenu && key.is_some()), "legacy undo {legacy}, {submenu}: {rows:?}");
        }
        // These have no shortcut that would stand in for a lost letter.
        for row in ["Stroke…", "Find and Replace Text…", "Define Brush Preset…"] {
            assert!(rows.iter().any(|(label, key)| label == row && key.is_some()), "legacy undo {legacy}, {row}: {rows:?}");
        }
    }
}

/// #27033: a translated Edit menu hands out its letters in row order as before, with none held for a submenu. The bar is
/// drawn alone, since a whole app frame takes its language from the preferences.
#[test]
fn a_translated_edit_menu_holds_no_letter_for_its_submenus() {
    let german = crate::i18n::fixture_lang("de", "\tFade…\tFarbe…\n");
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    let mut h: Harness<'static, Box<PhotocraftApp>> = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_context(app.ctx().clone())
        .with_max_steps(64)
        .build_ui_state(move |ui, app: &mut Box<PhotocraftApp>| crate::i18n::with_language(german, || super::bar::menu_bar(app, ui)), app);
    h.run_steps(4);
    alt(&mut h, Key::E);
    assert!(h.query_all_by_label_contains("Farbe").next().is_some(), "the menu is the translated one");
    assert_eq!(access_key(&h, "Find and Replace Text…").as_deref(), Some("A"), "the first row with a free A");
    assert_eq!(access_key(&h, "Transform"), None, "every letter of the label is taken by a row above it");
}

/// Every preferred row exists where the list says: a renamed command id would silently drop its letter. A held letter is
/// underlined where the label has it first, so one that starts a word must not come up in an earlier word: held, the S of
/// "Paste Special" would move to the s of "Paste".
#[test]
fn every_preferred_row_is_in_the_menu() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    // The macOS layout has Preferences in the application menu.
    craft::ui::testing::windows::set_os(app.ctx(), Os::Windows);
    // Transform has another title with no document open (#29673) and while anchors are selected.
    let no_document_bar = super::fresh_bar(&app);
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let bar = super::fresh_bar(&app);
    fn label_of<'a>(nodes: &'a [craft::menu::Node], key: &str) -> Option<&'a str> {
        nodes.iter().find_map(|node| match node {
            craft::menu::Node::Item(item) => (item.command.id == key).then_some(item.label.as_str()),
            craft::menu::Node::Submenu { label, children, .. } => {
                if label == key {
                    Some(label.as_str())
                } else {
                    label_of(children, key)
                }
            }
            _ => None,
        })
    }
    select_an_anchor(&mut app);
    let anchors_bar = super::fresh_bar(&app);
    for (key, letter) in super::bar::PREFERRED {
        let bar = match key {
            TRANSFORM_POINTS => &anchors_bar,
            TRANSFORM_PATH => &no_document_bar,
            _ => &bar,
        };
        let label = bar.menus.iter().find_map(|menu| if menu.title == key { Some(key) } else { label_of(&menu.children, key) });
        let label = label.unwrap_or_else(|| panic!("{key} is not in the menu bar"));
        let mut starts_a_word = label.char_indices().filter(|(_, c)| c.eq_ignore_ascii_case(&letter)).map(|(at, _)| at == 0 || label[..at].ends_with(' '));
        let first = starts_a_word.next().unwrap_or_else(|| panic!("{label} has no {letter}"));
        assert!(first || !starts_a_word.any(|start| start), "{letter} starts a later word of {label}");
    }
}

/// #36194: Layer › Video Layers has an underlined letter and pressing it opens the submenu.
#[test]
fn video_layers_has_a_letter_and_opens_its_submenu() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = two_layers();
    // Tall enough for the whole Layer menu: the submenu of a row scrolled out of view closes again.
    h.set_size(egui::vec2(1440.0, 1600.0));
    h.run_steps(3);
    alt(&mut h, Key::L);
    assert_eq!(access_key(&h, "Video Layers").as_deref(), Some("A"), "Video L_ayers");
    assert!(h.query_by_label("New Blank Video Layer").is_none(), "the submenu is closed");
    letter(&mut h, Key::A, "a");
    assert!(h.query_by_label("New Blank Video Layer").is_some(), "A opens Layer › Video Layers");
}

/// #36194: no two rows of the Layer menu share a letter, Export As… keeps a letter (X), and every Layer submenu that
/// had a letter before still has one alongside Video Layers.
#[test]
fn no_two_layer_rows_share_a_letter_and_submenus_keep_theirs() {
    let _english = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = two_layers();
    // Tall enough for the whole Layer menu: rows scrolled out of view have no place on screen.
    h.set_size(egui::vec2(1440.0, 1600.0));
    h.run_steps(3);
    alt(&mut h, Key::L);
    let rows = open_rows_with_anchor(&h, "Video Layers");
    assert!(rows.len() > 30, "the whole Layer menu: {rows:?}");
    let mut letters: Vec<&str> = rows.iter().filter_map(|(_, key)| key.as_deref()).collect();
    let held = letters.len();
    letters.sort_unstable();
    letters.dedup();
    assert_eq!(letters.len(), held, "duplicate Layer access keys: {rows:?}");
    for submenu in [
        "New",
        "Delete",
        "Layer Style",
        "Smart Filter",
        "New Fill Layer",
        "New Adjustment Layer",
        "New Filter Layer",
        "Layer Mask",
        "Vector Mask",
        "Smart Objects",
        "Video Layers",
        "Rasterize",
    ] {
        assert!(rows.iter().any(|(label, key)| label == submenu && key.is_some()), "Layer › {submenu} has no letter: {rows:?}");
    }
    assert_eq!(access_key(&h, "Export As…").as_deref(), Some("X"), "E_xport As…");
}
