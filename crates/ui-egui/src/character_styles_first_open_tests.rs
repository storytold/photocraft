//! #27594: Window > Character Styles and Window > Paragraph Styles open one tab group at the foot
//! of the default workspace's icon column, as in the reference application.

use craft::behavior::dock::{Action, DockPlacement};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{self, is_front, is_shown, probe::group_of};
use crate::panels::type_panels_ui::color_picker::{self, Kind};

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

/// A script's `{show: false}` closes only what is open beside the column, as for every panel of icons.
#[test]
fn show_false_closes_the_open_panel_and_leaves_the_layout() {
    for panel in PAIR {
        let mut app = app();
        choose(&mut app, panel);
        let layout = app.ui.docking.layout().clone();
        invoke(&mut app, &format!("window.panel.{panel}"), json!({"show": false}));
        assert!(!is_front(&app, panel), "{panel} is closed");
        assert_eq!(app.ui.docking.layout(), &layout, "{panel} keeps its icon and its tab");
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
    // Clone Source joined the column of icons (#27623).
    for panel in ["styles", "shapes", "toolPresets"] {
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

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, pos: egui::Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// With Auto-Collapse Iconic Panels a press beside the open panel closes it. One in the Color Picker of a style doesn't: a
/// paragraph style's picker ends with its panel. Nor does one in the options dialog of a character style.
#[test]
fn with_auto_collapse_a_style_panel_stays_open_under_its_color_picker() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for (kind, panel, command) in [(Kind::Character, "characterStyles", "type.characterStyle"), (Kind::Paragraph, "paragraphStyles", "type.paragraphStyle")] {
        let mut app = app();
        app.run("prefs.set", json!({"path": "workspace.autoCollapseIconPanels", "value": true})).unwrap();
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        let style = app.run(&format!("{command}.new"), json!({"fromSelection": false, "attrs": {"color": "#ff0000"}})).unwrap()["id"].as_u64().unwrap();
        choose(&mut app, panel);
        color_picker::open(&mut app, kind, u32::try_from(style).unwrap()).unwrap();
        let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Color Picker (Text Color)").rect();

        // Another colour in the picker's field, then OK.
        click(&mut h, dialog.min + vec2(100.0, 150.0));
        assert!(is_front(h.state(), panel) && h.state().dialog_open(), "{panel} stays open under the picker");
        let styles = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.active().unwrap().doc.text_styles.clone();
        let before = styles(&h);
        let press_ok = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
            let ok = h.get_all_by_role_and_label(Role::Button, "OK").last().expect("the top dialog's OK").rect().center();
            click(h, ok);
        };
        press_ok(&mut h);
        assert!(is_front(h.state(), panel));
        // A character style's picker stands on its options dialog, whose own OK sets the style (#28050).
        if kind == Kind::Character {
            press_ok(&mut h);
            assert!(is_front(h.state(), panel), "{panel} stays open under the options dialog");
        }
        assert!(!h.state().dialog_open());
        assert_ne!(styles(&h), before, "{panel}: OK gives the style its new colour");

        let canvas = crate::canvas::testing::view(h.state()).expect("the canvas shows a view").rect.center();
        click(&mut h, canvas);
        assert!(!is_front(h.state(), panel), "without the picker a press beside {panel} closes it again");
    }
}

/// The picker keeps only its own panel open. A press in it closes any other panel that is open beside the column.
#[test]
fn with_auto_collapse_another_panel_closes_under_the_color_picker_of_a_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for other in ["notes", "paragraphStyles"] {
        let mut app = app();
        app.run("prefs.set", json!({"path": "workspace.autoCollapseIconPanels", "value": true})).unwrap();
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        let style = app.run("type.characterStyle.new", json!({"fromSelection": false, "attrs": {"color": "#ff0000"}})).unwrap()["id"].as_u64().unwrap();
        choose(&mut app, "characterStyles");
        invoke(&mut app, "window.panel.float", json!({"panel": "characterStyles"}));
        choose(&mut app, other);
        color_picker::open(&mut app, Kind::Character, u32::try_from(style).unwrap()).unwrap();
        assert!(is_front(&app, other), "{other} is open when the picker opens");
        let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Color Picker (Text Color)").rect();
        click(&mut h, dialog.min + vec2(100.0, 150.0));
        assert!(!is_front(h.state(), other), "the press closes {other}");
        assert!(is_front(h.state(), "characterStyles") && h.state().dialog_open(), "the picker of the floating panel stays open");
    }
}
