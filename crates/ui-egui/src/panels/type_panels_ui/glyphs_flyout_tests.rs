//! #30300: the Glyphs panel's menu sorts the grid by glyph id or by code point and clears the recently used glyphs.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const BY_ID: &str = "Sort Glyphs by GID/CID";
const BY_UNICODE: &str = "Sort Glyphs by Unicode";
const CLEAR: &str = "Clear Recent Glyphs";

fn click(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(12);
}

fn open_menu(h: &mut AppHarness) {
    let at = h.get_by_role_and_label(Role::TabPanel, "Glyphs").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, at);
}

/// The open panel menu's rows, top to bottom: label, whether checked, whether greyed.
fn rows(h: &AppHarness) -> Vec<(String, bool, bool)> {
    let menu = h.query_all_by_role(Role::Menu).find(|menu| menu.query_by_label(CLEAR).is_some()).expect("the panel menu is open");
    menu.children_recursive()
        .filter(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio))
        .map(|node| {
            let n = node.accesskit_node();
            (n.label().unwrap_or_default().to_string(), n.toggled() == Some(Toggled::True), n.is_disabled())
        })
        .collect()
}

fn pick(h: &mut AppHarness, label: &str) {
    let at = h.get_by_label(label).rect().center();
    click(h, at);
}

/// The code points of the shown glyph cells, in reading order.
fn shown(h: &AppHarness) -> Vec<u32> {
    let mut cells: Vec<(Pos2, u32)> = h
        .get_by_role_and_label(Role::TabPanel, "Glyphs")
        .children_recursive()
        .filter_map(|node| {
            let label = node.accesskit_node().label()?;
            let code = u32::from_str_radix(label.rsplit_once(", U+")?.1, 16).ok()?;
            Some((node.rect().min, code))
        })
        .collect();
    cells.sort_by(|(a, _), (b, _)| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    cells.into_iter().map(|(_, code)| code).collect()
}

#[test]
fn the_panel_menu_sorts_the_grid_and_clears_the_recent_glyphs() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let _ = photocraft_text::shared();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    panel_docking::show_panel(&mut app, "glyphs", Some(true)).unwrap();
    app.run("window.panel.move", json!({"panel": "glyphs", "anchor": "layers", "zone": "tab"})).unwrap();
    panel_docking::show_panel(&mut app, "glyphs", Some(true)).unwrap();
    let mut h = app_harness(app);
    h.run_steps(8);

    let row = |label: &str, checked, greyed| (label.to_string(), checked, greyed);
    // The dock puts Tab Group first in every panel's menu (#19814).
    let tab_group = [row("Tab Group", false, false)];
    let closing = [row("Close", false, false), row("Close Tab Group", false, false)];
    let by_id = shown(&h);
    assert!(by_id.len() > 8, "the grid shows glyphs: {by_id:?}");
    let style = photocraft_doc::text::CharStyle { font_family: photocraft_text::fonts::DEFAULT_FAMILY.into(), ..Default::default() };
    let mapped = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.mapped_glyphs_for_style(&style);
    let ids: Vec<u32> = by_id.iter().map(|code| mapped.iter().find(|(c, _)| *c as u32 == *code).expect("the face maps the cell").1).collect();
    assert!(ids.is_sorted(), "by glyph id: {ids:?}");
    assert!(!by_id.is_sorted(), "which is not the bundled face's code point order: {by_id:?}");
    open_menu(&mut h);
    let expected = [&tab_group[..], &[row(BY_ID, true, false), row(BY_UNICODE, false, false), row(CLEAR, false, true)], &closing].concat();
    assert_eq!(rows(&h), expected);

    pick(&mut h, BY_UNICODE);
    let by_unicode = shown(&h);
    assert_eq!(by_unicode.first(), Some(&0x20));
    assert!(by_unicode.is_sorted(), "{by_unicode:?}");
    open_menu(&mut h);
    pick(&mut h, BY_ID);
    assert_eq!(shown(&h), by_id);
    open_menu(&mut h);
    pick(&mut h, BY_UNICODE);

    // Popped out from its icon the panel has the same menu, and the order stays.
    h.state_mut().ui.type_panels.glyph_settings.recent = vec!["b".into(), "a".into()];
    h.state_mut().run("window.panel.iconic", json!({"panel": "glyphs", "iconic": true})).unwrap();
    panel_docking::show_panel(h.state_mut(), "glyphs", Some(true)).unwrap();
    h.run_steps(8);
    assert!(!shown(&h).is_sorted(), "the recent glyphs show above the grid");
    let history = h.state().session.active().unwrap().history.past_len();
    open_menu(&mut h);
    let expected = [&tab_group[..], &[row(BY_ID, false, false), row(BY_UNICODE, true, false), row(CLEAR, false, false)], &closing].concat();
    assert_eq!(rows(&h), expected);
    pick(&mut h, CLEAR);
    assert_eq!(shown(&h).first(), Some(&0x20), "the recent row is empty");
    assert!(shown(&h).is_sorted());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
}
