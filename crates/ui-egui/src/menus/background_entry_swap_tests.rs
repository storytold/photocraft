//! Layer › New lists Layer from Background… or Background from Layer in one slot, never both (#16761).

use serde_json::json;

use super::*;
use crate::control::{ControlRequest, Reply};

const LAYER_FROM: &str = "layer.new.layerFromBackground";
const BACKGROUND_FROM: &str = "layer.new.backgroundFromLayer";

fn app(doc: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if doc {
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
    }
    app
}

/// The Layer › New rows the menu bar shows, as (id, label, enabled).
fn layer_new(app: &PhotocraftApp) -> Vec<(String, String, bool)> {
    menu_rows(app).into_iter().filter(|r| r.path == ["Layer", "New"]).map(|r| (r.command.id, r.label, r.enabled)).collect()
}

/// Which of the two entries `ui.menu.list` and Help search report.
fn listed_and_searched(app: &mut PhotocraftApp) -> (Vec<String>, Vec<String>) {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(listed) = crate::control::handle(app, &ctx, &req) else { panic!("ui.menu.list: expected an immediate reply") };
    let pair = |id: &str| id == LAYER_FROM || id == BACKGROUND_FROM;
    let listed = listed["result"].as_array().unwrap().iter().filter_map(|it| it["id"].as_str()).filter(|id| pair(id)).map(String::from).collect();
    let searched = crate::menus::help_entries(app, &ctx).iter().map(|e| e.command().id.clone()).filter(|id| pair(id)).collect();
    (listed, searched)
}

#[test]
fn with_a_background_only_layer_from_background_is_listed() {
    let mut a = app(true);
    assert!(a.session.active().unwrap().doc.background().is_some(), "a new white document has a Background");
    let rows = layer_new(&a);
    assert_eq!(rows[1].0, LAYER_FROM, "second entry of Layer › New: {rows:?}");
    assert!(rows[1].2, "Layer from Background… runs with the Background active");
    assert!(rows.iter().all(|r| r.0 != BACKGROUND_FROM), "{rows:?}");
    let (listed, searched) = listed_and_searched(&mut a);
    assert_eq!(listed, [LAYER_FROM]);
    assert_eq!(searched, [LAYER_FROM]);
}

#[test]
fn without_a_background_only_background_from_layer_is_listed_in_that_slot() {
    let mut a = app(true);
    a.run(LAYER_FROM, json!({})).unwrap();
    assert!(a.session.active().unwrap().doc.background().is_none());
    let rows = layer_new(&a);
    assert_eq!(rows[1].0, BACKGROUND_FROM, "Background from Layer takes the same slot: {rows:?}");
    assert_eq!(rows[1].1, "Background from Layer");
    assert!(rows[1].2, "it runs on the former Background");
    assert!(rows.iter().all(|r| r.0 != LAYER_FROM), "{rows:?}");
    let (listed, searched) = listed_and_searched(&mut a);
    assert_eq!(listed, [BACKGROUND_FROM]);
    assert_eq!(searched, [BACKGROUND_FROM]);
}

#[test]
fn with_no_document_the_slot_reads_layer_from_background_greyed() {
    let a = app(false);
    let rows = layer_new(&a);
    assert_eq!(rows[1].0, LAYER_FROM, "{rows:?}");
    assert!(!rows[1].2, "greyed with no document");
    assert!(rows.iter().all(|r| r.0 != BACKGROUND_FROM), "{rows:?}");
}

/// The Keyboard Shortcuts dialog reads the rows before the swap, so either command can take a shortcut at any time.
#[test]
fn the_keyboard_shortcuts_rows_keep_both_entries() {
    for doc in [false, true] {
        let rows = base_rows(&app(doc));
        for id in [LAYER_FROM, BACKGROUND_FROM] {
            assert!(rows.iter().any(|r| r.command.id == id), "doc {doc}: {id}");
        }
    }
}

// The native menu reads each submenu's own enabled state, so a nested Type › OpenType submenu whose rows are all greyed
// must be greyed itself (#18314).
/// The enabled flag of the submenu `english` (a child of Type › OpenType, or Type › OpenType itself for "OpenType").
fn enabled(bar: &MenuBar, english: &str) -> Option<bool> {
    fn find(nodes: &[Node], english: &str) -> Option<bool> {
        nodes.iter().find_map(|node| match node {
            Node::Submenu { label, english: e, enabled, children, .. } => {
                if e.as_deref().unwrap_or(label) == english {
                    Some(*enabled)
                } else {
                    find(children, english)
                }
            }
            _ => None,
        })
    }
    find(&bar.menus.iter().find(|menu| menu.title == "Type")?.children, english)
}

/// The Type menu's bar with the OpenType rows `available` marks enabled, and the other ones greyed.
fn bar_with(available: impl Fn(&str) -> bool) -> MenuBar {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut rows = menu_rows(&app);
    for row in rows.iter_mut().filter(|row| row.command.id.starts_with("type.openType.")) {
        row.enabled = available(&row.command.id);
    }
    let mut bar = from_items(&TOP_MENUS, &rows);
    opentype_submenu_availability(&mut bar);
    bar
}

#[test]
fn a_nested_submenu_with_every_row_greyed_is_greyed() {
    // Fractions and Numerals are available, no Stylistic Set: the font offers none for the language.
    let bar = bar_with(|id| !id.starts_with("type.openType.stylisticSets."));
    assert_eq!(enabled(&bar, "OpenType"), Some(true));
    assert_eq!(enabled(&bar, "Stylistic Sets"), Some(false), "no row of Stylistic Sets is available");
    assert_eq!(enabled(&bar, "Numerals"), Some(true), "Numerals keeps its rows");
    // One set available again: Stylistic Sets opens.
    let bar = bar_with(|id| id == "type.openType.stylisticSets.set1");
    assert_eq!(enabled(&bar, "OpenType"), Some(true));
    assert_eq!(enabled(&bar, "Stylistic Sets"), Some(true));
    assert_eq!(enabled(&bar, "Numerals"), Some(false), "no row of Numerals is available");
    // Nothing available: the whole submenu and every one inside it are greyed.
    let bar = bar_with(|_| false);
    for submenu in ["OpenType", "Stylistic Sets", "Numerals"] {
        assert_eq!(enabled(&bar, submenu), Some(false), "{submenu}");
    }
}
