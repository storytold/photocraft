//! #27623: Window > Clone Source opens the panel from the icon column beside the canvas, not in a window of its own.

use craft::behavior::dock::{Action, DockPlacement};
use egui::vec2;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{self, is_front, is_shown, probe::group_of};

const ID: &str = "cloneSource";

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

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
fn the_first_choice_opens_it_from_the_icon_column_with_no_window() {
    let mut app = app();
    assert!(!is_shown(&app, ID), "not shown before it is first opened");
    choose(&mut app, ID);
    assert!(is_shown(&app, ID) && is_front(&app, ID));
    assert!(!floats(&app, ID), "no floating window");
    assert!(column_of(&app, ID).1, "it is in the column of icons");
}

#[test]
fn it_is_a_group_of_its_own_below_the_groups_already_in_the_column() {
    let mut app = app();
    let (before, _) = column_of(&app, "navigator");
    choose(&mut app, ID);
    let (after, iconic) = column_of(&app, ID);
    assert!(iconic);
    assert_eq!(after[..before.len()], before[..], "the groups already there stay above it");
    assert_eq!(after[before.len()..], [vec![ID.to_owned()]], "alone in its group, last");
    assert_eq!(group_of(&app, ID), [ID]);
}

#[test]
fn the_options_bar_button_opens_it_at_the_same_place() {
    let mut menu = app();
    choose(&mut menu, ID);
    let mut bar = app();
    // The Clone Stamp and Healing Brush bars run this command with `show` true.
    invoke(&mut bar, "window.panel.cloneSource", json!({"show": true}));
    assert!(!floats(&bar, ID));
    assert_eq!(column_of(&bar, ID), column_of(&menu, ID));
}

#[test]
fn opening_info_from_the_same_column_collapses_it_to_its_icon() {
    let mut app = app();
    choose(&mut app, ID);
    assert!(is_front(&app, ID));
    choose(&mut app, "info");
    assert!(!is_front(&app, ID), "collapsed");
    assert!(is_shown(&app, ID), "its icon stays");
}

#[test]
fn choosing_it_again_collapses_it_and_the_icon_stays() {
    let mut app = app();
    choose(&mut app, ID);
    choose(&mut app, ID);
    assert!(!is_front(&app, ID) && is_shown(&app, ID));
}

#[test]
fn reset_puts_it_back_to_not_shown() {
    let mut app = app();
    choose(&mut app, ID);
    panel_docking::apply(&mut app, vec![Action::move_beside(ID.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    invoke(&mut app, "window.workspace.resetWorkspace", json!({}));
    assert!(!is_shown(&app, ID));
    choose(&mut app, ID);
    assert!(!floats(&app, ID) && column_of(&app, ID).1, "after Reset it opens in the icon column again");
}

#[test]
fn a_place_the_user_chose_is_kept_also_after_a_restart() {
    for float in [false, true] {
        let mut app = app();
        choose(&mut app, ID);
        if float {
            invoke(&mut app, "window.panel.float", json!({"panel": ID}));
        } else {
            panel_docking::apply(&mut app, vec![Action::move_beside(ID.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
        }
        invoke(&mut app, "window.panel.cloneSource", json!({"show": false}));
        let mut relaunched = self::app();
        panel_docking::load_at_launch(&mut relaunched, &crate::dock::snapshot(&app));
        for app in [&mut app, &mut relaunched] {
            choose(app, ID);
            if float {
                assert!(floats(app, ID), "floated stays floated");
            } else {
                assert!(group_of(app, "layers").contains(&ID.to_owned()), "docked beside Layers stays there");
            }
        }
    }
}

/// Before, Clone Source had a window of its own. A layout saved like that keeps it.
#[test]
fn a_layout_saved_with_its_window_keeps_the_window() {
    let mut old = app();
    choose(&mut old, ID);
    invoke(&mut old, "window.panel.float", json!({"panel": ID}));
    let mut loaded = app();
    panel_docking::load_at_launch(&mut loaded, &crate::dock::snapshot(&old));
    assert!(floats(&loaded, ID) && is_front(&loaded, ID));
}

#[test]
fn it_can_still_be_floated_at_its_size_and_the_other_floating_panels_still_float() {
    let mut app = app();
    choose(&mut app, ID);
    invoke(&mut app, "window.panel.float", json!({"panel": ID}));
    let window = app.ui.docking.layout().floating.iter().find(|window| window.contains(ID)).unwrap();
    assert_eq!(window.rect.size(), vec2(300.0, 360.0));
    for panel in ["styles", "shapes", "toolPresets"] {
        choose(&mut app, panel);
        assert!(floats(&app, panel), "{panel}");
    }
}
