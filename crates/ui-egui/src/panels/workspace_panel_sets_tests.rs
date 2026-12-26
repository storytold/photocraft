//! #28311: each built-in workspace opens the panels its kind of work needs, in the reference application's groups.

use serde_json::{Value, json};

use super::{LEGACY_GROUPS, NOTES, PANELS, TOOLBAR};
use crate::PhotocraftApp;
use crate::panels::panel_docking::{is_front, is_shown, show_panel};

type Groups = &'static [&'static [&'static str]];

/// Each workspace with the groups of its expanded column and of its icons, the front tab first.
const SETS: [(&str, Groups, Groups); 6] = [
    (
        "essentials",
        &[&["color", "swatches", "gradients", "patterns"], &["properties", "adjustments"], &["layers", "channels", "paths"]],
        &[&["actions", "history"]],
    ),
    ("graphicAndWeb", &[&["character", "paragraph", "glyphs"], &["properties", "layerComps"], &["layers"]], &[&["history", "color", "swatches"]]),
    (
        "motion",
        &[&["histogram", "info"], &["adjustments"], &["layers", "channels"]],
        &[&["history", "actions"], &["properties"], &["brushSettings", "brushes"], &["cloneSource"], &["character", "paragraph"]],
    ),
    (
        "painting",
        &[&["swatches", "navigator"], &["brushes"], &["layers", "channels", "paths"]],
        &[&["history"], &["brushSettings"], &["cloneSource"], &["toolPresets"]],
    ),
    (
        "photography",
        &[&["histogram", "navigator"], &["adjustments"], &["layers", "channels", "paths"]],
        &[&["history", "actions"], &["properties", "info"], &["cloneSource"]],
    ),
    // Our own workspace keeps the panels it had.
    ("pixelArt", &[&["color", "swatches", "gradients", "patterns"], &["layers", "channels", "paths"]], &[&["navigator", "histogram", "info"]]),
];

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap_or_else(|error| panic!("{id}: {error}"));
}

fn in_workspace(name: &str) -> Box<PhotocraftApp> {
    let mut app = app();
    invoke(&mut app, &format!("window.workspace.{name}"));
    invoke(&mut app, "workspace.reset");
    app
}

/// The groups of the column `panel` is in, the front tab of each, and whether it is a column of icons.
fn column_of(app: &PhotocraftApp, panel: &str) -> (Vec<Vec<String>>, Vec<String>, bool) {
    let layout = app.ui.docking.layout();
    let place = layout.place(&panel.to_owned()).expect("the panel is in the layout");
    let column = layout.column(&place).expect("the panel is in a column");
    let front = column.groups.iter().map(|group| group.active_panel().expect("a front tab").clone()).collect();
    (column.groups.iter().map(|group| group.panels.clone()).collect(), front, column.iconic)
}

#[test]
fn every_built_in_workspace_shows_its_own_groups_front_tabs_and_icons() {
    for (name, expanded, icons) in SETS {
        let app = in_workspace(name);
        for (groups, iconic) in [(expanded, false), (icons, true)] {
            let fronts: Vec<&str> = groups.iter().map(|tabs| tabs[0]).collect();
            let (shown, front, is_iconic) = column_of(&app, fronts[0]);
            assert_eq!(shown, groups, "{name}");
            assert_eq!(front, fronts, "{name}");
            assert_eq!(is_iconic, iconic, "{name}");
        }
        assert_eq!(is_shown(&app, "timeline"), name == "motion", "{name}");
        let docked: usize = expanded.iter().chain(icons).map(|tabs| tabs.len()).sum();
        let others = [TOOLBAR, "timeline"].into_iter().filter(|panel| is_shown(&app, panel)).count();
        assert_eq!(PANELS.iter().filter(|panel| is_shown(&app, panel.id)).count(), docked + others, "{name} shows nothing else");
    }
}

/// A panel closed out of a group that shows comes back into it alone: Color in Painting does not bring Histogram along.
#[test]
fn a_panel_a_workspace_does_not_show_opens_from_the_window_menu() {
    for (name, ..) in SETS {
        let start = in_workspace(name);
        for (_, members) in LEGACY_GROUPS {
            let group_shows = members.iter().any(|panel| is_shown(&start, panel));
            for panel in members.iter().chain([&NOTES]).filter(|panel| !is_shown(&start, panel)) {
                let mut app = in_workspace(name);
                invoke(&mut app, &format!("window.panel.{panel}"));
                assert!(is_front(&app, panel), "{name}: {panel}");
                if group_shows {
                    let opened: Vec<_> = PANELS.iter().filter(|entry| is_shown(&app, entry.id) && !is_shown(&start, entry.id)).map(|entry| entry.id).collect();
                    assert_eq!(opened, [*panel], "{name}");
                }
            }
        }
    }
}

/// Brush Settings is an icon of Painting, not a window left open: F5 twice and a restart keep it. In Essentials, where
/// the user opened it, a restart still closes it.
#[test]
fn the_brush_settings_icon_of_painting_stays() {
    for (name, stays) in [("painting", true), ("essentials", false)] {
        let mut app = in_workspace(name);
        app.session.prefs.edit(|prefs| prefs.workspace.remember_workspace_changes = true);
        if stays {
            show_panel(&mut app, "brushSettings", None).unwrap();
            assert!(is_front(&app, "brushSettings"));
            show_panel(&mut app, "brushSettings", None).unwrap();
            assert!(!is_front(&app, "brushSettings"));
        } else {
            show_panel(&mut app, "brushSettings", Some(true)).unwrap();
        }
        crate::dock::persist(&mut app);
        let mut session = photocraft_engine::Session::new();
        session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
        let mut restarted = PhotocraftApp::new(session, Default::default());
        crate::dock::restore(&mut restarted);
        assert_eq!(is_shown(&restarted, "brushSettings"), stays, "{name}");
    }
}

/// A save from before the dock was a workspace names only what it changed of the default of its time, and keeps the
/// rest of that default. A save that names no group shows today's.
#[test]
fn an_old_save_keeps_the_default_panels_of_its_time() {
    let load = |saved: Value| {
        let mut app = app();
        crate::dock::apply(&mut app, &saved);
        app
    };
    let old = load(json!({"panels": {"color": false}}));
    let (icons, _, iconic) = column_of(&old, "navigator");
    assert!(iconic);
    assert_eq!(icons, [&["navigator", "histogram", "info"][..], &["history", "actions", "layerComps"], &["brushes"]]);
    assert!(!is_shown(&old, "color"));

    let untouched = load(json!({"panels": {"status_bar": true}}));
    assert_eq!(untouched.ui.docking.layout(), super::default_workspace().layout());
}
