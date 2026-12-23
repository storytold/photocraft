//! #27594: Window > Character Styles and Window > Paragraph Styles open one tab group at the foot
//! of the default workspace's icon column, as in the reference application.

use craft::behavior::dock::{Action, DockPlacement};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{self, is_front, is_shown, probe::group_of};

const PAIR: [&str; 2] = ["paragraphStyles", "characterStyles"];

/// A fresh app: the default workspace, as a first launch shows it.
fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// Runs `id` as the Window and Type menus do.
fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn choose(app: &mut PhotocraftApp, panel: &str) {
    invoke(app, &format!("window.panel.{panel}"), json!({}));
}

fn floats(app: &PhotocraftApp, panel: &str) -> bool {
    app.ui.docking.layout().floating.iter().any(|window| window.contains(panel))
}

/// The tab groups of the column `panel` is in, top to bottom, and whether it is a column of icons.
fn column_of(app: &PhotocraftApp, panel: &str) -> (Vec<Vec<String>>, bool) {
    let layout = app.ui.docking.layout();
    let place = layout.place(&panel.to_owned()).expect("the panel is in the layout");
    let column = layout.column(&place).expect("the panel is in a column");
    (column.groups.iter().map(|group| group.panels.clone()).collect(), column.iconic)
}

#[test]
fn either_entry_opens_the_pair_with_its_panel_in_front() {
    for (id, front, behind) in [
        ("window.panel.characterStyles", "characterStyles", "paragraphStyles"),
        ("window.panel.paragraphStyles", "paragraphStyles", "characterStyles"),
        ("type.panels.characterStyles", "characterStyles", "paragraphStyles"),
        ("type.panels.paragraphStyles", "paragraphStyles", "characterStyles"),
    ] {
        let mut app = app();
        assert!(PAIR.iter().all(|panel| !is_shown(&app, panel)), "neither is shown before one is opened");
        invoke(&mut app, id, json!({}));
        assert_eq!(group_of(&app, front), PAIR, "{id}");
        assert!(is_front(&app, front) && !is_front(&app, behind), "{id}");
    }
}

#[test]
fn the_other_entry_brings_the_other_tab_to_the_front_of_the_same_group() {
    let mut app = app();
    choose(&mut app, "characterStyles");
    choose(&mut app, "paragraphStyles");
    assert_eq!(group_of(&app, "characterStyles"), PAIR);
    assert!(is_front(&app, "paragraphStyles") && !is_front(&app, "characterStyles"));
}

#[test]
fn the_group_is_the_last_one_of_the_icon_column() {
    let mut app = app();
    let (before, _) = column_of(&app, "navigator");
    choose(&mut app, "characterStyles");
    let (after, iconic) = column_of(&app, "characterStyles");
    assert!(iconic);
    assert_eq!(after[..before.len()], before[..], "the groups already there stay above it");
    assert_eq!(after[before.len()..], [PAIR]);
}

#[test]
fn reset_puts_both_back_to_not_shown() {
    let mut app = app();
    choose(&mut app, "characterStyles");
    panel_docking::apply(&mut app, vec![Action::move_beside("characterStyles".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    invoke(&mut app, "window.workspace.resetWorkspace", json!({}));
    assert!(PAIR.iter().all(|panel| !is_shown(&app, panel)));
    choose(&mut app, "characterStyles");
    assert_eq!(group_of(&app, "characterStyles"), PAIR, "opened after Reset it is the built-in group again");
}

#[test]
fn choosing_the_entry_of_the_panel_in_front_hides_that_panel() {
    for (front, other) in [("characterStyles", "paragraphStyles"), ("paragraphStyles", "characterStyles")] {
        let mut app = app();
        choose(&mut app, front);
        choose(&mut app, front);
        assert!(!is_shown(&app, front), "{front} is hidden");
        assert!(is_shown(&app, other) && !is_front(&app, other), "{other} keeps its icon, and nothing is open beside it");
        choose(&mut app, front);
        assert_eq!(group_of(&app, front), PAIR, "{front} comes back to its tab");
        assert!(is_front(&app, front));
    }
}

/// Hidden one at a time, they open again one at a time, as the tabs of the other groups do.
#[test]
fn hidden_one_by_one_each_comes_back_to_the_group() {
    let mut app = app();
    for panel in ["characterStyles", "paragraphStyles"] {
        // The first choice brings it to the front, the second hides it.
        choose(&mut app, panel);
        choose(&mut app, panel);
    }
    assert!(PAIR.iter().all(|panel| !is_shown(&app, panel)));
    choose(&mut app, "characterStyles");
    assert_eq!(group_of(&app, "characterStyles"), ["characterStyles"]);
    choose(&mut app, "paragraphStyles");
    assert_eq!(group_of(&app, "characterStyles"), PAIR);
}

#[test]
fn a_moved_panel_opens_where_the_user_put_it_also_after_a_restart() {
    let mut app = app();
    choose(&mut app, "characterStyles");
    panel_docking::apply(&mut app, vec![Action::move_beside("characterStyles".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    choose(&mut app, "paragraphStyles");
    invoke(&mut app, "window.panel.float", json!({"panel": "paragraphStyles"}));
    for panel in PAIR {
        invoke(&mut app, &format!("window.panel.{panel}"), json!({"show": false}));
    }
    let mut relaunched = self::app();
    panel_docking::load_at_launch(&mut relaunched, &crate::dock::snapshot(&app));
    for app in [&mut app, &mut relaunched] {
        assert!(PAIR.iter().all(|panel| !is_shown(app, panel)));
        for panel in PAIR {
            choose(app, panel);
        }
        assert!(group_of(app, "layers").contains(&"characterStyles".to_owned()));
        assert!(floats(app, "paragraphStyles"));
        assert_eq!(group_of(app, "paragraphStyles"), ["paragraphStyles"]);
    }
}

/// Before, each style panel had a window of its own. A layout saved like that keeps it, for the
/// panel that shows in it and for the one that is closed.
#[test]
fn a_layout_saved_with_a_window_for_each_keeps_the_windows() {
    let mut old = app();
    for panel in PAIR {
        choose(&mut old, panel);
        invoke(&mut old, "window.panel.float", json!({"panel": panel}));
    }
    invoke(&mut old, "window.panel.paragraphStyles", json!({"show": false}));
    let mut loaded = app();
    panel_docking::load_at_launch(&mut loaded, &crate::dock::snapshot(&old));
    assert!(floats(&loaded, "characterStyles") && is_front(&loaded, "characterStyles"));
    assert!(!is_shown(&loaded, "paragraphStyles"));
    choose(&mut loaded, "paragraphStyles");
    assert!(floats(&loaded, "paragraphStyles"));
    assert_eq!(group_of(&loaded, "characterStyles"), ["characterStyles"]);
}

#[test]
fn both_can_still_be_floated_and_the_other_floating_panels_still_float() {
    let mut app = app();
    for panel in PAIR {
        choose(&mut app, panel);
        invoke(&mut app, "window.panel.float", json!({"panel": panel}));
        assert!(floats(&app, panel), "{panel}");
        assert_eq!(group_of(&app, panel), [panel]);
    }
    for panel in ["styles", "shapes", "toolPresets", "cloneSource", "glyphs"] {
        choose(&mut app, panel);
        assert!(floats(&app, panel), "{panel}");
        assert_eq!(group_of(&app, panel), [panel]);
    }
}

#[test]
fn the_column_gains_two_icons_and_the_panel_opens_on_the_canvas_side() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    choose(&mut app, "characterStyles");
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    h.run_steps(8);
    let column = panel_docking::probe::dock_columns(&h.ctx);
    let icon = |label: &str| {
        let inside = |rect: egui::Rect| column.iter().any(|c| c.contains_rect(rect)) && rect.width() < 60.0;
        h.query_all_by_label(label).map(|node| node.rect()).find(|rect| inside(*rect)).unwrap_or_else(|| panic!("an icon named {label}"))
    };
    let (brushes, paragraph, character) = (icon("Brushes"), icon("Paragraph Styles"), icon("Character Styles"));
    assert!(brushes.bottom() <= paragraph.top() && paragraph.bottom() <= character.top(), "{brushes:?} {paragraph:?} {character:?}");
    let panel = h.get_by_role_and_label(Role::TabPanel, "Character Styles").rect();
    assert!(panel.right() <= character.left(), "{panel:?} is on the canvas side of {character:?}");
}
