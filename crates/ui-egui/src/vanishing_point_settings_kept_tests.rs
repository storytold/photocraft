//! Vanishing Point opens with the Stamp options and Grid Size it was last closed with (#28919).

use craft::imaging::ui::vanishing_point::{VanishingPointSettings, VanishingPointWorkspace};
use craft::ui::dialog::HostedWorkspace;
use egui_kittest::Harness;
use photocraft_engine::vp_cmds::VP;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#4080c0"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    Harness::builder().with_context(ctx).with_size(egui::vec2(1200.0, 800.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app)
}

fn open(h: &mut App) {
    let ctx = h.ctx.clone();
    crate::vp_ui::begin(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
}

fn set(h: &mut App, ui: Value) {
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, VP, &ui).unwrap();
    h.run_steps(4);
}

/// The open workspace's bar, and how many planes it has.
fn opened(h: &App) -> (VanishingPointSettings, usize) {
    let app = h.state();
    let id = app.vanishing.as_ref().expect("Vanishing Point is open").dialog;
    let workspace = app.framework.dialogs.get_by_id::<HostedWorkspace<VanishingPointWorkspace>>(id).unwrap().workspace();
    (*workspace.settings(), workspace.session().planes.len())
}

#[test]
fn stamp_options_and_grid_size_are_kept_after_ok_and_cancel() {
    for close in ["cancel", "commit"] {
        let mut h = harness();
        open(&mut h);
        let (first, _) = opened(&h);
        assert_eq!(first, VanishingPointSettings::default(), "the first opening uses the defaults");

        set(&mut h, json!({"gridSize": 40, "stamp": {"diameter": 77, "hardness": 20, "opacity": 60, "aligned": false}}));
        set(&mut h, json!({"planes": [{"corners": [[70, 60], [170, 60], [220, 150], [20, 150]]}]}));
        let (changed, planes) = opened(&h);
        assert_eq!(planes, 1);
        set(&mut h, json!({close: true}));
        assert!(h.state().vanishing.is_none(), "{close} closed the workspace");

        open(&mut h);
        let (again, planes) = opened(&h);
        assert_eq!((again.grid_size, again.stamp), (changed.grid_size, changed.stamp), "after {close}");
        let kept = (again.grid_size, again.stamp.diameter, again.stamp.hardness, again.stamp.opacity, again.stamp.aligned);
        assert_eq!(kept, (40.0, 77.0, 20.0, 60.0, false), "after {close}");
        if close == "cancel" {
            assert_eq!(planes, 0, "a cancelled session's planes are not kept");
        }
    }
}

#[test]
fn an_edit_and_a_cancel_in_one_request_keep_the_edit() {
    let mut h = harness();
    open(&mut h);
    set(&mut h, json!({"gridSize": 40, "stamp": {"diameter": 77}, "cancel": true}));
    assert!(h.state().vanishing.is_none(), "cancel closed the workspace");

    open(&mut h);
    let (again, _) = opened(&h);
    assert_eq!((again.grid_size, again.stamp.diameter), (40.0, 77.0));
}
