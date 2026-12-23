use craft::menu::{MenuRole, Node};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};
use crate::menus::view_cmds::SnapTo;

const TARGETS: [&str; 5] = ["guides", "grid", "layers", "slices", "documentBounds"];

fn snap_to_parent_enabled(app: &PhotocraftApp) -> bool {
    let bar = super::fresh_bar(app);
    let view = bar.menu(MenuRole::View).expect("View menu");
    view.children
        .iter()
        .find_map(|child| match child {
            Node::Submenu { label, english, enabled, .. } if english.as_deref().unwrap_or(label) == "Snap To" => Some(*enabled),
            _ => None,
        })
        .expect("View > Snap To submenu")
}

fn snap_to_rows(app: &mut PhotocraftApp) -> Vec<Value> {
    let ctx = app.ctx().clone();
    let (request, _response) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("menu list replies immediately") };
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"].as_array().unwrap().iter().filter(|item| item["path"] == json!(["View", "Snap To"])).cloned().collect()
}

fn row<'a>(rows: &'a [Value], target: &str) -> &'a Value {
    let id = format!("view.snapTo.{target}");
    rows.iter().find(|item| item["id"] == id).unwrap_or_else(|| panic!("missing {id}"))
}

fn invoke_snap_to(app: &mut PhotocraftApp, target: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let id = format!("view.snapTo.{target}");
    let (request, _response) = ControlRequest::new("ui.menu.invoke", json!({"id": id, "params": params}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("menu invoke replies immediately") };
    reply
}

#[test]
fn snap_to_submenu_disables_without_a_document_and_reenables_when_one_opens() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    assert!(!snap_to_parent_enabled(&app));
    let rows = snap_to_rows(&mut app);
    for target in TARGETS.into_iter().chain(["all"]) {
        assert_eq!(row(&rows, target)["enabled"], false, "{target}");
    }

    app.set_snap(false);
    let stored = app.ui.view.snap_to;
    let refused = invoke_snap_to(&mut app, "guides", json!({}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(app.ui.view.snap_to, stored);
    assert!(!app.active_snap(), "the refused click leaves View > Snap off");
    // The greyed submenu refuses every row, also None, which would clear every saved flag.
    let refused = invoke_snap_to(&mut app, "none", json!({}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(app.ui.view.snap_to, stored);

    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    assert!(snap_to_parent_enabled(&app));
    app.run("file.close", json!({})).unwrap();
    assert!(!snap_to_parent_enabled(&app));
}

#[test]
fn snap_to_targets_follow_extras_and_visibility_without_changing_stored_checks() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    app.ui.view.show.canvas_guides = false;
    app.ui.view.show.artboard_guides = false;
    app.ui.extras.guides = false;
    let stored = app.ui.view.snap_to;

    for extras in [false, true] {
        for (grid, slices) in [(false, true), (true, false)] {
            app.ui.view.extras = extras;
            app.ui.extras.grid = grid;
            app.ui.view.show.slices = slices;
            let rows = snap_to_rows(&mut app);
            for (target, expected) in [("guides", extras), ("grid", extras && grid), ("layers", true), ("slices", extras && slices), ("documentBounds", true)] {
                assert_eq!(row(&rows, target)["enabled"], expected, "{target} with Extras {extras}, Grid {grid}, Slices {slices}");
                assert_eq!(row(&rows, target)["checked"], true, "{target} keeps its stored mark");
            }
            assert_eq!(app.ui.view.snap_to, stored);
        }
    }
}

#[test]
fn snap_to_invoke_refuses_disabled_targets_without_changing_saved_flags() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    app.ui.extras.grid = true;
    app.ui.view.show.slices = true;
    let stored = app.ui.view.snap_to;
    let history = app.session.active().unwrap().history.past_len();
    let journal = app.session.journal.len();

    for target in ["guides", "grid", "slices"] {
        app.ui.view.extras = false;
        assert_eq!(row(&snap_to_rows(&mut app), target)["enabled"], false);
        let refused = invoke_snap_to(&mut app, target, json!({"on": false}));
        assert_eq!(refused["ok"], false, "{target}: {refused}");
        assert_eq!(app.ui.view.snap_to, stored, "{target} must keep its saved flag");
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
        assert_eq!(app.session.journal.len(), journal);

        app.ui.view.extras = true;
        assert_eq!(row(&snap_to_rows(&mut app), target)["enabled"], true);
        let accepted = invoke_snap_to(&mut app, target, json!({"on": false}));
        assert_eq!(accepted["ok"], true, "{target}: {accepted}");
        assert_eq!(row(&snap_to_rows(&mut app), target)["checked"], false);
        app.ui.view.snap_to = stored;
    }
}

#[test]
fn snap_to_all_counts_every_stored_target_even_when_snap_or_extras_is_off() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 48, "height": 32})).unwrap();
    app.ui.view.extras = false;
    let all = app.ui.view.snap_to;
    let one_unchecked: [SnapTo; TARGETS.len()] = [
        SnapTo { guides: false, ..all },
        SnapTo { grid: false, ..all },
        SnapTo { layers: false, ..all },
        SnapTo { slices: false, ..all },
        SnapTo { document_bounds: false, ..all },
    ];

    for master in [false, true] {
        app.ui.extras.snap = master;
        assert_eq!(row(&snap_to_rows(&mut app), "all")["enabled"], false);
        for (target, snap_to) in TARGETS.into_iter().zip(one_unchecked) {
            app.ui.view.snap_to = snap_to;
            let rows = snap_to_rows(&mut app);
            assert_eq!(row(&rows, "all")["enabled"], true, "{target} is unchecked with Snap {master}");
            assert_eq!(row(&rows, target)["checked"], false, "{target}");
            app.ui.view.snap_to = all;
        }
    }
}

#[test]
fn snap_to_keeps_existing_availability_in_unmeasured_document_types() {
    for (mode, depth, artboard) in [("rgb", 16, false), ("rgb", 32, false), ("rgb", 8, true), ("gray", 8, false)] {
        let mut app = PhotocraftApp::new(Session::new(), Default::default());
        app.run("file.new", json!({"width": 48, "height": 32, "mode": mode, "depth": depth, "artboard": artboard})).unwrap();
        app.ui.view.extras = false;
        assert!(snap_to_parent_enabled(&app));
        let rows = snap_to_rows(&mut app);
        for target in TARGETS.into_iter().chain(["all"]) {
            assert_eq!(row(&rows, target)["enabled"], true, "{target} in {mode}/{depth} with artboard={artboard}");
        }
    }
}
