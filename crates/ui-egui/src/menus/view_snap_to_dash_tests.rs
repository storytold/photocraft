//! While View › Snap is off, the checked View › Snap To targets show the mixed dash instead of a check (#19608).

use craft::menu::{ItemKind, Row};
use craft::window::policy::{CaptionFamily, Captions, Decision, Desktop, DesktopKind, Frame};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply};
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::menus::items::with_state;
use crate::menus::{menu_rows, row};
use crate::{PhotocraftApp, Services};

const TARGETS: [&str; 5] = ["view.snapTo.guides", "view.snapTo.grid", "view.snapTo.layers", "view.snapTo.slices", "view.snapTo.documentBounds"];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    app.sync_views();
    app
}

fn menu(app: &mut PhotocraftApp, id: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap()
}

fn set_snap(app: &mut PhotocraftApp, on: bool) {
    if app.active_snap() != on {
        assert_eq!(menu(app, "view.snap", json!({})), on);
    }
    assert_eq!(app.active_snap(), on);
}

fn kind(app: &PhotocraftApp, id: &str) -> ItemKind {
    row(&menu_rows(app), id).unwrap_or_else(|| panic!("missing row {id}")).kind
}

fn listed_checked(app: &mut PhotocraftApp) -> Vec<Value> {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("ui.menu.list replies immediately") };
    let rows = reply["result"].as_array().expect("ui.menu.list returns rows");
    TARGETS.iter().map(|id| rows.iter().find(|row| row["id"] == *id).unwrap_or_else(|| panic!("missing row {id}"))["checked"].clone()).collect()
}

#[test]
fn checked_targets_are_dashed_only_while_snap_is_off() {
    let mut app = app();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);

    set_snap(&mut app, false);
    for id in TARGETS {
        assert_eq!(kind(&app, id), ItemKind::Mixed, "{id} with Snap off");
    }
    assert_eq!(kind(&app, "view.snap"), ItemKind::Check(false), "View › Snap keeps its own plain mark");
    assert!(matches!(kind(&app, "view.show.grid"), ItemKind::Check(_)), "other View toggles keep a plain mark");

    set_snap(&mut app, true);
    for id in TARGETS {
        assert_eq!(kind(&app, id), ItemKind::Check(true), "{id} with Snap on");
    }
    assert_eq!(kind(&app, "view.snap"), ItemKind::Check(true));
    assert!(matches!(kind(&app, "view.show.grid"), ItemKind::Check(_)));
}

#[test]
fn unchecked_targets_show_no_mark_in_either_mode() {
    let mut app = app();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);
    for id in ["view.snapTo.layers", "view.snapTo.slices"] {
        assert_eq!(menu(&mut app, id, json!({"on": false})), false);
    }
    for on in [false, true] {
        set_snap(&mut app, on);
        for id in ["view.snapTo.layers", "view.snapTo.slices"] {
            assert_eq!(kind(&app, id), ItemKind::Check(false), "{id} with Snap {on}");
        }
        let still_checked = if on { ItemKind::Check(true) } else { ItemKind::Mixed };
        for id in ["view.snapTo.guides", "view.snapTo.grid", "view.snapTo.documentBounds"] {
            assert_eq!(kind(&app, id), still_checked, "{id} with Snap {on}");
        }
    }
}

#[test]
fn greyed_grid_and_slices_rows_keep_the_dash_and_their_greying() {
    let mut app = app();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);
    for (on, want) in [(false, ItemKind::Mixed), (true, ItemKind::Check(true))] {
        set_snap(&mut app, on);
        for (id, label) in [("view.snapTo.grid", "Grid"), ("view.snapTo.slices", "Slices")] {
            let greyed = with_state(&app, id, Row::new(&["View", "Snap To"], id, label).enabled(false));
            assert_eq!(greyed.kind, want, "{id} with Snap {on}");
            assert!(!greyed.enabled, "{id} stays greyed with Snap {on}");
        }
    }
}

#[test]
fn menu_list_reports_the_targets_as_checked_in_both_modes() {
    let mut app = app();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);
    for on in [false, true] {
        set_snap(&mut app, on);
        assert_eq!(listed_checked(&mut app), vec![Value::Bool(true); TARGETS.len()], "Snap {on}");
    }
}

/// The Mac layout model of the menu bar (what craft-menu hands to AppKit) carries the mixed kind for a checked
/// target: Snap off, on, and off again (#23447). It reads the model's kinds only; the mark AppKit draws for them is
/// checked in craft-libs, on macOS.
#[test]
fn the_macos_menu_layout_dashes_a_checked_target_while_snap_is_off() {
    let mut app = app();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);
    assert_eq!(menu(&mut app, "view.snapTo.layers", json!({"on": false})), false);
    for on in [false, true, false] {
        set_snap(&mut app, on);
        let ctx = app.ctx().clone();
        let bar = crate::menus::native_menu::laid_out(&mut app, &ctx).bar;
        let kind = |id: &str| bar.items().into_iter().find(|item| item.command.id == id).unwrap_or_else(|| panic!("missing item {id}")).kind;
        let checked = if on { ItemKind::Check(true) } else { ItemKind::Mixed };
        for id in TARGETS {
            let want = if id == "view.snapTo.layers" { ItemKind::Check(false) } else { checked };
            assert_eq!(kind(id), want, "{id} with Snap {on}");
        }
    }
}

/// Extras off greys Guides, Grid and Slices; the Mac layout keeps their kind and their greying (#23447).
#[test]
fn the_macos_menu_layout_keeps_the_dash_on_greyed_targets() {
    let mut app = app();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);
    assert_eq!(menu(&mut app, "view.extras", json!({"on": false})), false);
    let greyed = ["view.snapTo.guides", "view.snapTo.grid", "view.snapTo.slices"];
    for on in [false, true, false] {
        set_snap(&mut app, on);
        let ctx = app.ctx().clone();
        let bar = crate::menus::native_menu::laid_out(&mut app, &ctx).bar;
        let item = |id: &str| bar.items().into_iter().find(|item| item.command.id == id).unwrap_or_else(|| panic!("missing item {id}"));
        let checked = if on { ItemKind::Check(true) } else { ItemKind::Mixed };
        for id in TARGETS {
            let item = item(id);
            assert_eq!(item.kind, checked, "{id} with Snap {on}");
            assert_eq!(item.enabled, !greyed.contains(&id), "{id} greying with Snap {on}");
        }
    }
}

#[test]
fn the_in_window_menu_reports_a_dashed_target_as_mixed() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 48, "height": 32})).unwrap();

    // Use the in-window bar even on hosts that ordinarily use a native menu bar.
    let ctx = egui::Context::default();
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout: craft::window::Layout::default() });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    PhotocraftApp::setup_window(&ctx, Default::default(), Decision { frame, overridden: None, desktop }, None);
    let mut app = PhotocraftApp::with_context(ctx, session, Services::default());
    app.sync_views();
    assert_eq!(menu(&mut app, "view.snapTo.all", json!({})), true);
    set_snap(&mut app, false);
    assert_eq!(menu(&mut app, "view.snapTo.layers", json!({"on": false})), false);
    let mut h = app_harness(app);

    let at = h.get_by_role_and_label(Role::MenuItem, "View").rect().center();
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(6);
    let at = h.get_by_role_and_label(Role::MenuItem, "Snap To").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(6);

    let bounds = h.get_by_role_and_label(Role::MenuItemCheckBox, "Document Bounds");
    assert_eq!(bounds.accesskit_node().toggled(), Some(Toggled::Mixed), "a checked target reads as mixed with Snap off");
    let layers = h.get_by_role_and_label(Role::MenuItemCheckBox, "Layers");
    assert_eq!(layers.accesskit_node().toggled(), Some(Toggled::False), "an unchecked target reads as unchecked");
}
