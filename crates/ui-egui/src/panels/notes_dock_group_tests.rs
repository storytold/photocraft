//! #31280: Window › Notes opens a two-tab group with Layer Comps and Notes (Notes active), keeping History and
//! Actions in their own group while preserving saved and legacy layouts.

use craft::behavior::DockSide;
use craft::behavior::dock::{Action, DockPlacement, PanelPlace};
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking::{is_front, is_shown, legacy_view, probe};

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Default::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap_or_else(|error| panic!("{id}: {error}"));
}

#[test]
fn essentials_reset_opens_notes_with_layer_comps_only_and_keeps_history_actions_separate() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app();
    invoke(&mut app, "window.workspace.essentials", json!({}));
    invoke(&mut app, "workspace.reset", json!({}));

    assert_eq!(probe::group_of(&app, "history"), ["history", "actions"]);
    assert_eq!(probe::group_of(&app, "layerComps"), ["layerComps"]);
    assert!(!is_shown(&app, "notes"));

    invoke(&mut app, "window.panel.notes", json!({}));

    assert_eq!(probe::group_of(&app, "notes"), ["layerComps", "notes"]);
    assert_eq!(probe::group_of(&app, "history"), ["history", "actions"]);
    assert!(is_front(&app, "notes"), "Notes is the active tab");
    assert!(!is_front(&app, "layerComps"));

    let layout = app.ui.docking.layout();
    let notes_place = layout.place(&"notes".to_owned()).expect("Notes is docked");
    assert!(matches!(notes_place, PanelPlace::Dock { .. }));
    assert!(layout.opens_in_flyout(&"notes".to_owned()), "Notes opens beside the icon column");

    // Verify rendered UI: Layer Comps icon sits above Notes icon, and both flyout tab titles fit without cut-off.
    app.run("file.new", json!({ "width": 64, "height": 64 })).unwrap();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(6);

    let comps_tab = h.get_by_role_and_label(Role::Tab, "Layer Comps");
    let notes_tab = h.get_by_role_and_label(Role::Tab, "Notes");
    assert_eq!(notes_tab.accesskit_node().is_selected(), Some(true), "Notes tab is active");
    assert_ne!(comps_tab.accesskit_node().is_selected(), Some(true), "Layer Comps tab is inactive");

    let comps_rect = comps_tab.rect();
    let notes_rect = notes_tab.rect();
    assert!(comps_rect.max.x <= notes_rect.min.x + 1.0, "Layer Comps tab sits left of Notes tab without overlap");
    let font = egui::TextStyle::Small.resolve(&h.ctx.global_style());
    for (label, rect) in [("Layer Comps", comps_rect), ("Notes", notes_rect)] {
        let text_width = h.ctx.fonts_mut(|fonts| fonts.layout_no_wrap(label.to_owned(), font.clone(), egui::Color32::WHITE).size().x);
        assert!(rect.width() >= text_width, "{label} tab ({:.1}pt) must fit its label ({:.1}pt)", rect.width(), text_width);
    }

    // In the icon column, Layer Comps sits above Notes.
    let comps_icon = h.get_by_role_and_label(Role::Button, "Layer Comps").rect();
    let notes_icon = h.get_by_role_and_label(Role::Button, "Notes").rect();
    assert!(comps_icon.center().y < notes_icon.center().y, "Layer Comps icon is above Notes icon");
}

#[test]
fn plugins_still_opens_in_history_and_actions_group() {
    let mut app = app();
    invoke(&mut app, "window.panel.plugins", json!({}));
    assert_eq!(probe::group_of(&app, "plugins"), ["history", "actions", "plugins"]);
    assert_eq!(probe::group_of(&app, "layerComps"), ["layerComps"]);
}

#[test]
fn other_builtin_workspaces_keep_notes_in_the_layer_comps_group() {
    for workspace in ["coreTools", "photography", "painting", "pixelArt", "graphicAndWeb", "motion"] {
        let mut app = app();
        invoke(&mut app, "window.workspace.select", json!({ "name": workspace }));
        invoke(&mut app, "window.panel.layerComps", json!({ "show": true }));
        invoke(&mut app, "window.panel.notes", json!({ "show": true }));
        assert_eq!(probe::group_of(&app, "notes"), ["layerComps", "notes"], "{workspace}: Notes shares the Layer Comps group");
        assert!(is_front(&app, "notes"), "{workspace}: Notes is active");
    }
}

#[test]
fn saved_and_legacy_layouts_load_unchanged() {
    // 1. A saved workspace whose History group holds History, Actions, Layer Comps, and Notes loads unchanged.
    let mut saved_app = app();
    invoke(&mut saved_app, "window.panel.notes", json!({ "show": true }));
    crate::panel_docking::apply(
        &mut saved_app,
        vec![
            Action::move_beside("layerComps".to_owned(), "actions".to_owned(), DockPlacement::tab(None)),
            Action::move_beside("notes".to_owned(), "layerComps".to_owned(), DockPlacement::tab(None)),
        ],
    )
    .unwrap();
    assert_eq!(probe::group_of(&saved_app, "history"), ["history", "actions", "layerComps", "notes"]);
    let snapshot = crate::dock::snapshot(&saved_app);

    let mut restored = app();
    crate::dock::apply(&mut restored, &snapshot);
    assert_eq!(probe::group_of(&restored, "history"), ["history", "actions", "layerComps", "notes"]);

    // 2. Pre-docking legacy settings (LEGACY_GROUPS) still read history/actions/layerComps indices and hidden tabs.
    let old = json!({
        "panels": {
            "layers": true, "history": true, "properties": true, "color": true, "navigator": true,
            "toolbar": true, "options_bar": true, "status_bar": true, "brush_settings": false, "brushes": true,
            "character": false, "toolbar_double": false, "dock": true, "rail": true, "menu_bar": true
        },
        "dockTabs": {"properties": 0, "color": 0, "layers": 0, "navigator": 0, "history": 2, "character": 0, "brushes": 0},
        "dock": {
            "order": [], "heights": {}, "collapsed": [],
            "hidden_tabs": {},
            "tabOrder": {}
        },
        "timelineOpen": false
    });
    let mut migrated = app();
    crate::dock::apply(&mut migrated, &old);
    assert!(is_shown(&migrated, "layerComps"), "legacy history group keeps Layer Comps open");
    // Layer Comps starts as the active tab of its own group, so index 2 is seen in the actions it makes; index 1
    // makes Actions the active tab of the History group, which starts on History.
    let index_2 = crate::panel_docking::legacy_actions(&migrated, None, old.get("dockTabs"), None).unwrap();
    assert!(index_2.contains(&Action::activate("layerComps".to_owned())), "`dockTabs.history: 2` selects Layer Comps");
    let mut old_index_1 = old.clone();
    old_index_1["dockTabs"]["history"] = json!(1);
    let mut second = app();
    crate::dock::apply(&mut second, &old_index_1);
    let layout = second.ui.docking.layout();
    let place = layout.place(&"history".to_owned()).expect("History is docked");
    assert_eq!(layout.group(&place).expect("History is in a dock group").active_panel(), Some(&"actions".to_owned()), "`dockTabs.history: 1` selects Actions");
    assert_eq!(legacy_view(&migrated)["panels"]["history"], json!(true));
    assert_eq!(legacy_view(&migrated)["dockTabs"]["history"], json!(2), "migrated `dockTabs.history: 2` reads back as Layer Comps");
    assert_eq!(legacy_view(&second)["dockTabs"]["history"], json!(1), "migrated `dockTabs.history: 1` reads back as Actions");
}

#[test]
fn ui_set_dock_tabs_history_round_trips_layer_comps() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let control = |app: &mut PhotocraftApp, op: &str, params: Value| {
        let (request, _) = crate::control::ControlRequest::new(op, params);
        match crate::control::handle(app, &ctx, &request) {
            crate::control::Reply::Done(value) => value,
            _ => panic!("{op} must reply synchronously"),
        }
    };

    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["dockTabs"]["history"], json!(0));

    // Selecting index 2 activates Layer Comps and reads back as 2 via `ui.inspect` even while History remains active in its own group.
    assert_eq!(control(&mut app, "ui.set", json!({"dockTabs": {"history": 2}}))["ok"], json!(true));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["dockTabs"]["history"], json!(2), "`dockTabs.history: 2` reads back as 2");

    // Selecting a tab in an unrelated legacy group preserves `dockTabs.history = 2` via `ui.set` merge.
    assert_eq!(control(&mut app, "ui.set", json!({"dockTabs": {"color": 1}}))["ok"], json!(true));
    let inspect = control(&mut app, "ui.inspect", json!({}));
    assert_eq!(inspect["result"]["dockTabs"]["color"], json!(1));
    assert_eq!(inspect["result"]["dockTabs"]["history"], json!(2), "unrelated `ui.set` keeps `dockTabs.history` at 2");

    // Selecting index 0 or 1 switches the read-back back to History or Actions.
    assert_eq!(control(&mut app, "ui.set", json!({"dockTabs": {"history": 1}}))["ok"], json!(true));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["dockTabs"]["history"], json!(1));
    assert_eq!(control(&mut app, "ui.set", json!({"dockTabs": {"history": 0}}))["ok"], json!(true));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["dockTabs"]["history"], json!(0));
    assert_eq!(control(&mut app, "ui.set", json!({"dockTabs": {"history": 2}}))["ok"], json!(true));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["dockTabs"]["history"], json!(2));

    // Opening Notes puts Notes in front of Layer Comps, so Layer Comps is no longer selected and History (0) wins.
    invoke(&mut app, "window.panel.notes", json!({ "show": true }));
    assert_eq!(control(&mut app, "ui.inspect", json!({}))["result"]["dockTabs"]["history"], json!(0));
}

#[test]
fn legacy_collapse_minimizes_every_dock_group_of_the_legacy_group() {
    let mut app = app();
    let dock = json!({"collapsed": ["history"]});
    let actions = crate::panel_docking::legacy_actions(&app, None, None, Some(&dock)).unwrap();
    crate::panel_docking::apply(&mut app, actions).unwrap();
    let minimized = |panel: &str| {
        let layout = app.ui.docking.layout();
        let place = layout.place(&panel.to_owned()).expect("panel is docked");
        layout.group(&place).expect("panel is in a dock group").minimized
    };
    assert!(minimized("history"), "History group is minimized");
    assert!(minimized("layerComps"), "Layer Comps group is minimized with it");
    assert!(!minimized("navigator"), "other groups stay as they were");
}

#[test]
fn legacy_collapse_leaves_a_dock_group_shared_with_another_legacy_group_to_that_group() {
    let mut app = app();
    crate::panel_docking::apply(&mut app, vec![Action::move_beside("layerComps".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    let dock = json!({"collapsed": ["history"]});
    let actions = crate::panel_docking::legacy_actions(&app, None, None, Some(&dock)).unwrap();
    crate::panel_docking::apply(&mut app, actions).unwrap();
    let minimized = |panel: &str| {
        let layout = app.ui.docking.layout();
        let place = layout.place(&panel.to_owned()).expect("panel is docked");
        layout.group(&place).expect("panel is in a dock group").minimized
    };
    assert!(minimized("history"), "History group is minimized");
    assert!(!minimized("layers"), "Layers is not named, so its group (now holding Layer Comps) stays expanded");
}

#[test]
fn legacy_collapse_skips_a_panel_in_a_tab_frame_without_a_minimized_state() {
    let mut app = app();
    crate::panel_docking::apply(&mut app, vec![Action::move_beside("layerComps".to_owned(), "canvas".to_owned(), DockPlacement::Split(DockSide::Bottom))])
        .unwrap();
    let layout = app.ui.docking.layout();
    let place = layout.place(&"layerComps".to_owned()).expect("Layer Comps is docked");
    assert!(layout.group(&place).is_none(), "Layer Comps sits in a tab frame, not a column group");
    let dock = json!({"collapsed": ["history"]});
    let actions = crate::panel_docking::legacy_actions(&app, None, None, Some(&dock)).unwrap();
    crate::panel_docking::apply(&mut app, actions).unwrap();
    let layout = app.ui.docking.layout();
    let place = layout.place(&"history".to_owned()).expect("History is docked");
    assert!(layout.group(&place).expect("History is in a dock group").minimized, "History group is minimized");
}

/// Closes the History group, then reopens it with it named in `dock.collapsed`, as one `ui.set` does.
fn reopen_collapsed_history(app: &mut PhotocraftApp) {
    let hide = json!({"history": false});
    let actions = crate::panel_docking::legacy_actions(app, Some(&hide), None, None).unwrap();
    crate::panel_docking::apply(app, actions).unwrap();
    assert!(!is_shown(app, "layerComps"), "the legacy History group is hidden");
    let show = json!({"history": true});
    let dock = json!({"collapsed": ["history"]});
    let actions = crate::panel_docking::legacy_actions(app, Some(&show), None, Some(&dock)).unwrap();
    crate::panel_docking::apply(app, actions).unwrap();
}

#[test]
fn legacy_collapse_skips_a_reopened_panel_that_returns_to_a_tab_frame() {
    let mut app = app();
    crate::panel_docking::apply(&mut app, vec![Action::move_beside("layerComps".to_owned(), "canvas".to_owned(), DockPlacement::Split(DockSide::Bottom))])
        .unwrap();
    reopen_collapsed_history(&mut app);
    let layout = app.ui.docking.layout();
    let place = layout.place(&"history".to_owned()).expect("History is docked");
    assert!(layout.group(&place).expect("History is in a dock group").minimized, "History group is minimized");
    let place = layout.place(&"layerComps".to_owned()).expect("Layer Comps is back");
    assert!(layout.group(&place).is_none(), "Layer Comps returns to its tab frame");
}

#[test]
fn legacy_collapse_leaves_the_group_a_reopened_panel_returns_to_with_its_legacy_group() {
    let mut app = app();
    crate::panel_docking::apply(&mut app, vec![Action::move_beside("layerComps".to_owned(), "layers".to_owned(), DockPlacement::tab(None))]).unwrap();
    reopen_collapsed_history(&mut app);
    let layout = app.ui.docking.layout();
    let place = layout.place(&"layers".to_owned()).expect("Layers is docked");
    assert!(!layout.group(&place).expect("Layers is in a dock group").minimized, "Layers is not named, so its group stays expanded");
    let place = layout.place(&"history".to_owned()).expect("History is docked");
    assert!(layout.group(&place).expect("History is in a dock group").minimized, "History group is minimized");
}

#[test]
fn legacy_collapse_of_a_dock_group_shared_by_two_legacy_groups_is_the_same_on_every_request() {
    let mut app = app();
    // Swatches (Color) and Layer Comps (History) are neither the first shown panel of their legacy group.
    crate::panel_docking::apply(&mut app, vec![Action::move_beside("swatches".to_owned(), "layerComps".to_owned(), DockPlacement::tab(None))]).unwrap();
    assert_eq!(probe::group_of(&app, "layerComps"), ["layerComps", "swatches"]);
    let minimized = |app: &PhotocraftApp| {
        let layout = app.ui.docking.layout();
        let place = layout.place(&"layerComps".to_owned()).expect("Layer Comps is docked");
        layout.group(&place).expect("Layer Comps is in a dock group").minimized
    };
    for request in [json!({"collapsed": ["history"]}), json!({"collapsed": ["history"]}), json!({"collapsed": []}), json!({"collapsed": []})] {
        let collapsed = request["collapsed"].as_array().is_some_and(|names| !names.is_empty());
        let actions = crate::panel_docking::legacy_actions(&app, None, None, Some(&request)).unwrap();
        crate::panel_docking::apply(&mut app, actions).unwrap();
        assert_eq!(minimized(&app), collapsed, "{request}");
    }
}
