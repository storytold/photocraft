//! #30298: Window > Glyphs opens the panel from an icon of its own in the default workspace's icon column.

use craft::behavior::dock::{Action, DockPlacement};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{self, is_front, is_shown, probe::group_of};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn choose_glyphs(app: &mut PhotocraftApp) {
    invoke(app, "window.panel.glyphs", json!({}));
}

fn floats(app: &PhotocraftApp) -> bool {
    app.ui.docking.layout().floating.iter().any(|window| window.contains("glyphs"))
}

/// Whether Glyphs is an icon in the column Navigator is in, a group of its own.
fn has_its_own_icon(app: &PhotocraftApp) -> bool {
    let layout = app.ui.docking.layout();
    let column = |panel: &str| layout.place(&panel.to_owned()).and_then(|place| layout.column(&place));
    column("glyphs").is_some_and(|glyphs| glyphs.iconic && column("navigator") == Some(glyphs)) && group_of(app, "glyphs") == ["glyphs"]
}

fn close_glyphs(app: &mut PhotocraftApp) {
    invoke(app, "window.panel.close", json!({"panel": "glyphs"}));
}

#[test]
fn glyphs_opens_from_its_own_icon_and_close_takes_the_icon_away() {
    let mut app = app();
    assert!(!is_shown(&app, "glyphs"), "not shown before it is opened");
    choose_glyphs(&mut app);
    assert!(has_its_own_icon(&app) && is_front(&app, "glyphs"));
    let size = [Action::resize_flyout_width("glyphs".to_owned(), Some(420.0)), Action::resize_flyout_height("glyphs".to_owned(), Some(330.0))];
    panel_docking::apply(&mut app, size.to_vec()).unwrap();
    let opened = app.ui.docking.layout().clone();

    choose_glyphs(&mut app);
    assert!(has_its_own_icon(&app) && !is_front(&app, "glyphs"), "the entry collapses it to its icon");

    invoke(&mut app, "window.panel.close", json!({"panel": "glyphs"}));
    assert!(!is_shown(&app, "glyphs"));
    choose_glyphs(&mut app);
    assert!(is_front(&app, "glyphs"));
    assert_eq!(app.ui.docking.layout(), &opened, "the same place and the user's size as before Close");
}

/// Not measured in the reference application, so as before.
#[test]
fn in_another_built_in_workspace_glyphs_still_floats_at_first() {
    let mut app = app();
    invoke(&mut app, "window.workspace.graphicAndWeb", json!({}));
    choose_glyphs(&mut app);
    assert!(floats(&app) && is_front(&app, "glyphs"));
}

/// The tab groups of the column of icons Navigator is in, top to bottom.
fn icon_groups(app: &PhotocraftApp) -> Vec<Vec<String>> {
    let layout = app.ui.docking.layout();
    let column = layout.place(&"navigator".to_owned()).and_then(|place| layout.column(&place)).expect("Navigator is in a column");
    column.groups.iter().map(|group| group.panels.clone()).collect()
}

const STYLES: [&str; 2] = ["paragraphStyles", "characterStyles"];

fn beside_layers(app: &mut PhotocraftApp, panel: &str) {
    panel_docking::apply(app, vec![Action::move_beside(panel.to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
}

fn close(app: &mut PhotocraftApp, panel: &str) {
    invoke(app, "window.panel.closeGroup", json!({"panel": panel}));
}

/// Both at the foot of the column of icons: the style group, then Glyphs, whichever opens first and after Close.
#[test]
fn glyphs_opens_below_the_style_group_in_either_order() {
    for order in [["glyphs", "characterStyles"], ["characterStyles", "glyphs"]] {
        let mut app = app();
        for _ in 0..2 {
            for panel in order {
                invoke(&mut app, &format!("window.panel.{panel}"), json!({}));
            }
            let groups = icon_groups(&app);
            assert_eq!(groups[groups.len() - 2..], [STYLES.to_vec(), vec!["glyphs"]], "{order:?}");
            for panel in order {
                close(&mut app, panel);
            }
        }
    }
}

#[test]
fn moving_glyphs_does_not_move_the_style_panels() {
    for closed in [false, true] {
        for styles_first in [false, true] {
            let mut app = app();
            // Opened and closed beside Glyphs before it moves.
            if styles_first {
                choose_glyphs(&mut app);
                invoke(&mut app, "window.panel.characterStyles", json!({}));
                close(&mut app, "characterStyles");
            }
            choose_glyphs(&mut app);
            beside_layers(&mut app, "glyphs");
            if closed {
                close_glyphs(&mut app);
            }
            invoke(&mut app, "window.panel.characterStyles", json!({}));
            assert_eq!(icon_groups(&app).last().unwrap(), &STYLES, "closed: {closed}, styles first: {styles_first}");
        }
    }
}

#[test]
fn moving_the_style_panels_does_not_move_glyphs() {
    for glyphs_first in [false, true] {
        let mut app = app();
        if glyphs_first {
            choose_glyphs(&mut app);
        }
        invoke(&mut app, "window.panel.characterStyles", json!({}));
        if glyphs_first {
            close_glyphs(&mut app);
        }
        close(&mut app, "characterStyles");
        invoke(&mut app, "window.panel.characterStyles", json!({}));
        for panel in STYLES {
            beside_layers(&mut app, panel);
        }
        choose_glyphs(&mut app);
        assert!(has_its_own_icon(&app), "Glyphs first: {glyphs_first}");
    }
}

/// Dock Panel returns a floated panel to where it floated from, not after the style panels.
#[test]
fn dock_panel_returns_floated_glyphs_to_the_icon_column() {
    let mut app = app();
    invoke(&mut app, "window.panel.characterStyles", json!({}));
    choose_glyphs(&mut app);
    invoke(&mut app, "window.panel.float", json!({"panel": "glyphs"}));
    for panel in STYLES {
        beside_layers(&mut app, panel);
    }
    invoke(&mut app, "window.panel.dock", json!({"panel": "glyphs"}));
    assert!(has_its_own_icon(&app));
}

/// An order the user chose, and a locked workspace, which still opens panels.
#[test]
fn glyphs_keeps_an_order_above_the_style_group_and_opens_below_it_when_locked() {
    let mut app = app();
    invoke(&mut app, "window.panel.characterStyles", json!({}));
    choose_glyphs(&mut app);
    panel_docking::apply(&mut app, vec![Action::step_group("glyphs".to_owned(), true)]).unwrap();
    let chosen = icon_groups(&app);
    close_glyphs(&mut app);
    choose_glyphs(&mut app);
    assert_eq!(icon_groups(&app), chosen);

    let mut locked = self::app();
    invoke(&mut locked, "window.panel.characterStyles", json!({}));
    locked.workspaces.set.locked = true;
    choose_glyphs(&mut locked);
    assert_eq!(icon_groups(&locked).last().unwrap(), &["glyphs"]);
}

/// The user's place for Glyphs, docked or floating, holds after it is closed and through a saved layout.
#[test]
fn a_place_the_user_chose_is_kept_after_a_restart() {
    for docked in [true, false] {
        let mut before = app();
        choose_glyphs(&mut before);
        if docked {
            panel_docking::apply(&mut before, vec![Action::move_beside("glyphs".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
        } else {
            invoke(&mut before, "window.panel.float", json!({"panel": "glyphs"}));
        }
        invoke(&mut before, "window.panel.close", json!({"panel": "glyphs"}));
        let mut relaunched = app();
        panel_docking::load_at_launch(&mut relaunched, &crate::dock::snapshot(&before));
        assert!(!is_shown(&relaunched, "glyphs"));
        choose_glyphs(&mut relaunched);
        assert_eq!((group_of(&relaunched, "glyphs").contains(&"layers".to_owned()), floats(&relaunched)), (docked, !docked));
    }
}

/// With only Glyphs and the style group in their column, the place the dock records for either on Close is beside the
/// other, not the neighbouring column the layout offers when a group is alone in its column.
#[test]
fn a_column_of_only_glyphs_and_the_style_group_keeps_them_linked() {
    for glyphs_closes in [true, false] {
        let mut app = app();
        invoke(&mut app, "window.panel.characterStyles", json!({}));
        choose_glyphs(&mut app);
        let others: Vec<String> = icon_groups(&app).into_iter().flatten().filter(|panel| panel != "glyphs" && !STYLES.contains(&panel.as_str())).collect();
        for panel in others.iter().filter(|panel| *panel != "layers") {
            beside_layers(&mut app, panel);
        }
        let layout = app.ui.docking.layout();
        let column = layout.place(&"glyphs".to_owned()).and_then(|place| layout.column(&place)).expect("Glyphs is in a column");
        let groups: Vec<_> = column.groups.iter().map(|group| group.panels.clone()).collect();
        assert_eq!(groups, [STYLES.to_vec(), vec!["glyphs"]]);
        let (closed, anchors): (&[&str], &[&str]) = if glyphs_closes { (&["glyphs"], &STYLES) } else { (&STYLES, &["glyphs"]) };
        if glyphs_closes {
            close_glyphs(&mut app);
        } else {
            close(&mut app, "characterStyles");
        }
        // The group closes as a whole: its second tab is recorded beside the first, the first beside the neighbour.
        let hidden = app.ui.docking.hidden();
        let places: Vec<_> = hidden.iter().filter(|(panel, _)| closed.contains(&panel.as_str())).map(|(_, location)| location).collect();
        assert!(!places.is_empty(), "closed panels keep a place");
        assert!(
            places.iter().any(|location| {
                matches!(location.placement, DockPlacement::Group { .. }) && location.anchor.as_deref().is_some_and(|anchor| anchors.contains(&anchor))
            }),
            "{closed:?}: {:?}",
            places.iter().map(|location| (&location.anchor, &location.placement)).collect::<Vec<_>>()
        );
        assert!(places.iter().all(|location| !matches!(location.placement, DockPlacement::Column { .. })), "{closed:?}");
    }
}
