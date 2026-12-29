//! #12603: Clone Stamp opens and closes the Clone Source panel from its options bar.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::CloneStamp;
    let mut h = Harness::builder().with_size(vec2(1800.0, 300.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn control<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("could not find the {label} control"))
}

#[test]
fn clone_stamp_toggle_tracks_clone_source_without_changing_brush_settings() {
    const BRUSH: &str = "Toggle the Brush Settings panel";
    const SOURCE: &str = "Toggle the Clone Source panel";
    let mut h = bar();
    let brush = h.get_by_role_and_label(Role::Button, BRUSH).rect();
    let source = h.get_by_role_and_label(Role::Button, SOURCE).rect();
    let mode = control(&h, Role::ComboBox, "Mode").rect();
    assert!(brush.right() <= source.left() && source.right() <= mode.left(), "Brush Settings, Clone Source, then Mode");

    let toggled = |h: &Harness<'static, Box<PhotocraftApp>>, label| h.get_by_role_and_label(Role::Button, label).accesskit_node().toggled();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.brushSettings", json!({"show": true})).unwrap();
    h.run_steps(3);
    assert_eq!(toggled(&h, SOURCE), Some(Toggled::False));
    for (shown, expected) in [(true, Toggled::True), (false, Toggled::False)] {
        h.get_by_role_and_label(Role::Button, SOURCE).click();
        h.run_steps(3);
        // The panel opens from its icon; the button closing it collapses it and the icon stays.
        assert_eq!(crate::panel_docking::is_front(h.state(), "cloneSource"), shown);
        assert_eq!(toggled(&h, SOURCE), Some(expected));
        assert_eq!(toggled(&h, BRUSH), Some(Toggled::True));
    }
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.cloneSource", json!({"show": true})).unwrap();
    h.run_steps(3);
    assert_eq!(toggled(&h, SOURCE), Some(Toggled::True), "tracks the Window menu");
}

#[test]
fn clone_stamp_toggle_matches_window_menu_for_a_collapsed_flyout() {
    const SOURCE: &str = "Toggle the Clone Source panel";
    const ID: &str = "cloneSource";
    let mut h = bar();
    let ctx = h.ctx.clone();
    for (command, params) in [
        ("window.panel.cloneSource", json!({"show": true})),
        ("window.panel.dock", json!({"panel": ID, "side": "start"})),
        ("window.panel.iconic", json!({"panel": ID, "iconic": true})),
        // It opens from its icon now, so the flyout starts open: close it to start from the collapsed icon.
        ("window.panel.cloneSource", json!({"show": false})),
    ] {
        crate::menus::invoke(h.state_mut(), &ctx, command, params).unwrap();
    }
    h.run_steps(3);
    assert!(h.state().ui.docking.layout().opens_in_flyout(&ID.to_owned()));
    for (click, expected) in [(false, false), (true, true), (true, false), (true, true)] {
        if click {
            h.get_by_role_and_label(Role::Button, SOURCE).click();
            h.run_steps(3);
        }
        assert!(crate::panel_docking::is_shown(h.state(), ID), "the panel stays in the dock");
        assert_eq!(h.state().ui.flyout.as_deref() == Some(ID), expected, "the flyout's visibility");
        let (request, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
        let crate::control::Reply::Done(listed) = crate::control::handle(h.state_mut(), &ctx, &request) else {
            panic!("expected an immediate Window menu listing");
        };
        let menu_item = listed["result"].as_array().unwrap().iter().find(|item| item["id"] == "window.panel.cloneSource").unwrap();
        assert_eq!(menu_item["checked"], expected, "Window menu check");
        let button = h.get_by_role_and_label(Role::Button, SOURCE);
        assert_eq!(button.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True), expected, "options bar check");
    }
}

#[test]
fn closing_docked_clone_source_invalidates_the_memoized_options_bar() {
    const BRUSH: &str = "Toggle the Brush Settings panel";
    const SOURCE: &str = "Toggle the Clone Source panel";
    const ID: &str = "cloneSource";
    for tool in [Tool::CloneStamp, Tool::Healing] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
        app.ui.tool = tool;
        let ctx = app.ctx().clone();
        for (command, params) in [
            ("window.panel.brushSettings", json!({"show": true})),
            ("window.panel.cloneSource", json!({"show": true})),
            ("window.panel.dock", json!({"panel": ID, "side": "start"})),
            ("window.panel.iconic", json!({"panel": ID, "iconic": true})),
        ] {
            crate::menus::invoke(&mut app, &ctx, command, params).unwrap();
        }
        assert!(app.ui.docking.layout().opens_in_flyout(&ID.to_owned()));
        crate::panel_docking::show_panel(&mut app, ID, Some(true)).unwrap();
        let mut h = Harness::builder().with_context(ctx).with_size(vec2(1800.0, 300.0)).build_ui_state(
            |ui, app| {
                let _ = craft::ui::shell::AppShell::embedded(craft::ui::runtime::env::WindowKey::new("options"))
                    .options_bar(true, |app| Some(crate::panels::region_versions::options_bar(app)), |ui, _, app| crate::panels::options_bar(app, ui))
                    .options_bar_layout(|app| Some(crate::panels::region_versions::options_bar_layout(app)))
                    .show(ui, app);
            },
            app,
        );
        let toggled = |h: &Harness<'static, Box<PhotocraftApp>>, label| h.get_by_role_and_label(Role::Button, label).accesskit_node().toggled();
        h.run_steps(5);
        assert_eq!(toggled(&h, SOURCE), Some(Toggled::True));
        if tool == Tool::CloneStamp {
            assert_eq!(toggled(&h, BRUSH), Some(Toggled::True));
        } else {
            assert!(h.query_by_role_and_label(Role::Button, BRUSH).is_none());
        }

        let options_bar = crate::panels::region_versions::options_bar(h.state());
        let layout = crate::panels::region_versions::options_bar_layout(h.state());
        // The same flyout-only transition as a dock close; no input reaches the shell options region.
        assert!(!crate::panel_docking::show_panel(h.state_mut(), ID, Some(false)).unwrap());
        assert!(crate::panel_docking::is_shown(h.state(), ID));
        assert!(h.state().ui.flyout.is_none());
        assert_ne!(crate::panels::region_versions::options_bar(h.state()), options_bar);
        assert_ne!(crate::panels::region_versions::options_bar_layout(h.state()), layout);

        h.run_steps(5);
        assert_eq!(toggled(&h, SOURCE), Some(Toggled::False));
        if tool == Tool::CloneStamp {
            assert_eq!(toggled(&h, BRUSH), Some(Toggled::True));
        } else {
            assert!(h.query_by_role_and_label(Role::Button, BRUSH).is_none());
        }
    }
}

#[test]
fn clone_source_tab_check_matches_window_and_can_restore_a_minimized_group() {
    const ID: &str = "cloneSource";
    const TOGGLE: &str = "Toggle the Clone Source panel";
    let mut h = bar();
    let ctx = h.ctx.clone();
    for (command, params) in [
        ("window.panel.cloneSource", json!({"show": true})),
        ("window.panel.move", json!({"panel": ID, "anchor": "layers"})),
        ("window.panel.layers", json!({"show": true})),
    ] {
        crate::menus::invoke(h.state_mut(), &ctx, command, params).unwrap();
    }
    h.run_steps(3);
    assert!(crate::panel_docking::is_shown(h.state(), ID), "Clone Source stays in the group");
    assert!(!crate::panel_docking::is_front(h.state(), ID), "Layers is in front");
    let toggled = |h: &Harness<'static, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::Button, TOGGLE).accesskit_node().toggled();
    assert!(!crate::panel_docking::window_menu_checked(h.state(), ID));
    assert_eq!(toggled(&h), Some(Toggled::False), "the toolbar and Window menu both leave a background tab unchecked");

    let before = crate::panels::region_versions::options_bar(h.state());
    let layout_before = crate::panels::region_versions::options_bar_layout(h.state());
    h.get_by_role_and_label(Role::Button, TOGGLE).click();
    h.run_steps(3);
    assert!(crate::panel_docking::is_front(h.state(), ID), "the implicit toggle activates the background tab");
    assert_eq!(toggled(&h), Some(Toggled::True));
    assert_ne!(crate::panels::region_versions::options_bar(h.state()), before);
    assert_ne!(crate::panels::region_versions::options_bar_layout(h.state()), layout_before);

    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.minimize", json!({"panel": ID, "minimized": true})).unwrap();
    h.run_steps(3);
    assert!(!crate::panel_docking::is_front(h.state(), ID), "the group is minimized");
    assert!(crate::panel_docking::window_menu_checked(h.state(), ID), "its active tab is still checked");
    assert_eq!(toggled(&h), Some(Toggled::True));
    h.get_by_role_and_label(Role::Button, TOGGLE).click();
    h.run_steps(3);
    assert!(crate::panel_docking::is_front(h.state(), ID), "the implicit toggle restores the minimized group");
    assert_eq!(toggled(&h), Some(Toggled::True));
}
