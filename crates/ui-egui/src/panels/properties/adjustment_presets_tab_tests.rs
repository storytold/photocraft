//! The Adjustments panel's tabs and its Presets tab (#27430): the tabs, the groups that open and close by click and
//! by keyboard, the tiles that apply their preset by click and by keyboard, and the mark of a preset the document
//! does not take.

use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Key, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::cmd::adjustment_presets_cmds::{GROUPS, PRESETS};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type Panel = Harness<'static, Box<PhotocraftApp>>;

/// The Adjustments panel over a new document of `mode`, in English.
fn panel(mode: &str) -> Panel {
    panel_in(mode, crate::i18n::Lang::EN)
}

/// The Adjustments panel over a new document of `mode`, drawn in `lang`.
fn panel_in(mode: &str, lang: crate::i18n::Lang) -> Panel {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(320.0, 900.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            crate::i18n::with_language(lang, || super::super::panel(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    if !mode.is_empty() {
        run(&mut h, "file.new", json!({"width": 16, "height": 16, "mode": mode}));
    }
    h
}

fn run(h: &mut Panel, id: &str, params: Value) {
    h.state_mut().session.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    h.run_steps(4);
}

/// Shows the Presets tab by a click on it.
fn open_presets(h: &mut Panel) {
    h.get_by_role_and_label(Role::Tab, "Presets").click();
    h.run_steps(4);
}

/// The names of the tiles shown, in order.
fn tiles(h: &Panel) -> Vec<String> {
    h.query_all_by_role(Role::ListItem).filter_map(|tile| tile.accesskit_node().label()).collect()
}

/// Whether the group's header says it is open.
fn open(h: &Panel, group: &str) -> bool {
    h.get_by_role_and_label(Role::Heading, group).accesskit_node().data().is_expanded() == Some(true)
}

/// The layers at the top level, and the history's length and last entry.
fn document(h: &Panel) -> (usize, usize, Option<String>) {
    let state = h.state().session.active().unwrap();
    (state.doc.layers.len(), state.history.past_len(), state.history.entries().last().cloned())
}

/// The role and name of the node with the keyboard focus.
fn focused(h: &Panel) -> Option<(Role, String)> {
    let node = h.query_all(egui_kittest::kittest::By::new()).find(|node| node.accesskit_node().is_focused())?;
    Some((node.accesskit_node().role(), node.accesskit_node().label().unwrap_or_default()))
}

fn press(h: &mut Panel, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

/// Whether the last frame drew a line from corner to corner of `rect`, bottom left to top right.
fn crossed(h: &Panel, rect: Rect) -> bool {
    fn walk(shape: &Shape, rect: Rect, found: &mut bool) {
        match shape {
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, rect, found)),
            Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, rect, found)),
            Shape::LineSegment { points: [from, to], stroke } => {
                let inside = rect.expand(1.0).contains(*from) && rect.expand(1.0).contains(*to);
                *found |= inside && stroke.width > 0.0 && to.x - from.x > rect.width() * 0.5 && from.y - to.y > rect.width() * 0.5;
            }
            _ => {}
        }
    }
    let mut found = false;
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, rect, &mut found));
    found
}

#[test]
fn the_panel_has_both_tabs_and_the_presets_tab_shows_every_preset_by_group() {
    let mut h = panel("rgb");
    let tabs: Vec<_> =
        h.query_all_by_role(Role::Tab).map(|tab| (tab.accesskit_node().label().unwrap_or_default(), tab.accesskit_node().is_selected())).collect();
    assert_eq!(tabs, [("Presets".to_string(), Some(false)), ("Single adjustments".to_string(), Some(true))], "the panel opens on the single adjustments");
    assert!(h.query_by_role_and_label(Role::Button, "Levels").is_some(), "the single adjustments are the page shown");
    assert!(tiles(&h).is_empty());

    open_presets(&mut h);
    assert_eq!(h.get_by_role_and_label(Role::Tab, "Presets").accesskit_node().is_selected(), Some(true));
    assert!(h.query_by_role_and_label(Role::Button, "Levels").is_none(), "the Presets page takes the panel");
    assert_eq!(tiles(&h), PRESETS.iter().map(|preset| preset.name.to_string()).collect::<Vec<_>>(), "every tile is named by its preset");
    for group in GROUPS {
        assert!(open(&h, group), "{group} starts open");
    }
    assert!(h.query_all_by_role(Role::ListItem).all(|tile| !tile.accesskit_node().is_disabled()), "RGB takes every preset");

    h.get_by_role_and_label(Role::Tab, "Single adjustments").click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Button, "Levels").is_some());
    assert!(tiles(&h).is_empty());
}

#[test]
fn a_click_on_a_tile_adds_its_group_in_one_history_state_and_marks_the_tile() {
    let mut h = panel("rgb");
    open_presets(&mut h);
    let (layers, past, _) = document(&h);
    h.get_by_role_and_label(Role::ListItem, "Punch").click();
    h.run_steps(4);
    assert_eq!(document(&h), (layers + 1, past + 1, Some("Applied Preset Tone - Punch".to_string())));
    let state = h.state().session.active().unwrap();
    let group = state.doc.layers.last().unwrap();
    assert_eq!((group.name.as_str(), group.children().map(<[_]>::len)), ("Tone - Punch", Some(2)));
    assert_eq!(h.get_by_role_and_label(Role::ListItem, "Punch").accesskit_node().is_selected(), Some(true), "the clicked tile is marked");
    assert!(!h.state().ui.status_error);
}

#[test]
fn the_keyboard_reaches_a_tile_and_applies_it() {
    let mut h = panel("rgb");
    open_presets(&mut h);
    h.get_by_role_and_label(Role::Tab, "Presets").focus();
    h.run_steps(4);
    press(&mut h, Key::Tab);
    assert_eq!(focused(&h), Some((Role::ListBox, "Adjustment presets".to_string())), "Tab enters the presets");
    press(&mut h, Key::ArrowDown);
    assert_eq!(focused(&h), Some((Role::ListItem, "Open Shadows".to_string())));
    press(&mut h, Key::ArrowRight);
    assert_eq!(focused(&h), Some((Role::ListItem, "Soft Contrast".to_string())));
    let (layers, past, _) = document(&h);
    press(&mut h, Key::Enter);
    assert_eq!(document(&h), (layers + 1, past + 1, Some("Applied Preset Tone - Soft Contrast".to_string())), "Enter applies the tile");
    // Every tile is a stop of the arrow keys: End reaches the last one.
    press(&mut h, Key::End);
    assert_eq!(focused(&h), Some((Role::ListItem, "Poster Pop".to_string())));
}

#[test]
fn a_group_closes_and_opens_by_a_click_on_its_header() {
    let mut h = panel("rgb");
    open_presets(&mut h);
    let in_tone = PRESETS.iter().filter(|preset| preset.group == "Tone").count();
    h.get_by_role_and_label(Role::Heading, "Tone").click();
    h.run_steps(4);
    assert!(!open(&h, "Tone"), "a click on the header closes the group");
    assert_eq!(tiles(&h).len(), PRESETS.len() - in_tone, "its tiles are gone");
    assert!(open(&h, "Color"), "the other groups stay open");
    h.get_by_role_and_label(Role::Heading, "Tone").click();
    h.run_steps(4);
    assert!(open(&h, "Tone"), "a second click opens it");
    assert_eq!(tiles(&h).len(), PRESETS.len());
    // The disclosure in the header toggles once per click too.
    h.get_by_role_and_label(Role::Button, "Tone").click();
    h.run_steps(4);
    assert!(!open(&h, "Tone"));
    // The group stays closed over a switch of tabs.
    h.get_by_role_and_label(Role::Tab, "Single adjustments").click();
    h.run_steps(4);
    open_presets(&mut h);
    assert!(!open(&h, "Tone"));
}

#[test]
fn a_group_closes_and_opens_by_keyboard() {
    let mut h = panel("rgb");
    open_presets(&mut h);
    h.get_by_role_and_label(Role::Tab, "Presets").focus();
    h.run_steps(4);
    press(&mut h, Key::Tab);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowUp);
    assert_eq!(focused(&h), Some((Role::Heading, "Tone".to_string())), "the header is a stop above its tiles");
    press(&mut h, Key::ArrowLeft);
    assert!(!open(&h, "Tone"), "Left closes the group");
    press(&mut h, Key::ArrowRight);
    assert!(open(&h, "Tone"), "Right opens it");
}

#[test]
fn a_preset_the_document_does_not_take_is_disabled_says_why_and_is_crossed_out() {
    let mut h = panel("cmyk");
    open_presets(&mut h);
    let why = h.state().session.disabled_reason("layer.newAdjustmentLayer.blackWhite").expect("CMYK refuses Black & White");
    let gray = h.get_by_role_and_label(Role::ListItem, "Plain Gray");
    assert!(gray.accesskit_node().is_disabled());
    assert_eq!(gray.accesskit_node().description(), Some(format!("Black & White: {why}")), "the reason is its description");
    assert!(crossed(&h, gray.rect()), "a line crosses its picture");
    let curves = h.get_by_role_and_label(Role::ListItem, "Open Shadows");
    assert!(curves.accesskit_node().is_disabled(), "a recipe written for RGB channels is off in CMYK");
    assert!(crossed(&h, curves.rect()));
    let cool = h.get_by_role_and_label(Role::ListItem, "Cool Morning");
    assert!(!cool.accesskit_node().is_disabled(), "CMYK takes a preset of Photo Filter and Brightness/Contrast");
    assert!(!crossed(&h, cool.rect()), "an available tile has no line");

    let before = document(&h);
    h.get_by_role_and_label(Role::ListItem, "Plain Gray").click();
    h.run_steps(4);
    assert_eq!(document(&h), before, "a click on it adds no layer and no history state");
    h.get_by_role_and_label(Role::ListItem, "Cool Morning").click();
    h.run_steps(4);
    assert_eq!(document(&h).2, Some("Applied Preset Color - Cool Morning".to_string()));
}

#[test]
fn no_document_disables_every_tile() {
    let mut h = panel("");
    open_presets(&mut h);
    let tiles: Vec<_> = h.query_all_by_role(Role::ListItem).collect();
    assert_eq!(tiles.len(), PRESETS.len());
    for tile in tiles {
        assert!(tile.accesskit_node().is_disabled());
        assert_eq!(tile.accesskit_node().description().as_deref(), Some("no document open"));
        assert!(crossed(&h, tile.rect()));
    }
}

/// The tiles follow the document: a mode change greys and frees them without reopening the panel.
#[test]
fn the_tiles_follow_the_document() {
    let mut h = panel("rgb");
    open_presets(&mut h);
    let greyed = |h: &Panel| h.get_by_role_and_label(Role::ListItem, "Plain Gray").accesskit_node().is_disabled();
    assert!(!greyed(&h));
    run(&mut h, "image.mode.grayscale", json!({}));
    assert!(greyed(&h), "the same document in Grayscale greys it");
    run(&mut h, "image.mode.rgb", json!({}));
    assert!(!greyed(&h), "back in RGB it is free again");
}

/// The reason on a greyed tile is built from translated parts: a composed English sentence matches no catalog key.
#[test]
fn the_reason_on_a_greyed_tile_is_translated_part_by_part() {
    const FRENCH: &str = "\tPresets\tPréréglages\n\t{kind}: {reason}\t{kind} : {reason}\n\tBlack & White\tNoir et blanc\n\
                          \tits {kind} settings are written for RGB documents\tses réglages {kind} sont écrits pour RGB\n\tCurves\tCourbes\n";
    let mut h = panel_in("cmyk", crate::i18n::fixture_lang("fr", FRENCH));
    h.get_by_role_and_label(Role::Tab, "Préréglages").click();
    h.run_steps(4);
    let why = h.state().session.disabled_reason("layer.newAdjustmentLayer.blackWhite").expect("CMYK refuses Black & White");
    let gray = h.get_by_role_and_label(Role::ListItem, "Plain Gray");
    assert_eq!(gray.accesskit_node().description(), Some(format!("Noir et blanc : {why}")), "the template and the adjustment's name are translated");
    let curves = h.get_by_role_and_label(Role::ListItem, "Open Shadows");
    assert_eq!(curves.accesskit_node().description().as_deref(), Some("ses réglages Courbes sont écrits pour RGB"));
}

/// The tiles and the group headers are named in the interface language, with the English name as the key; a name
/// the catalog lacks shows in English.
#[test]
fn the_tiles_are_named_in_the_interface_language() {
    const FRENCH: &str = "\tPresets\tPréréglages\n\tTone\tTonalité\n\tPunch\tÉclat\n";
    let mut h = panel_in("rgb", crate::i18n::fixture_lang("fr", FRENCH));
    h.get_by_role_and_label(Role::Tab, "Préréglages").click();
    h.run_steps(4);
    let names = tiles(&h);
    assert!(names.iter().any(|name| name == "Éclat"), "a translated preset is named in French: {names:?}");
    assert!(!names.iter().any(|name| name == "Punch"), "its English name is not what a screen reader hears");
    assert!(names.iter().any(|name| name == "Open Shadows"), "a name the catalog lacks shows in English");
    assert!(open(&h, "Tonalité"), "the group header is translated too");
}
