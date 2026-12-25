//! #28521: with a layer mask, an alpha channel or the Quick Mask targeted that the history source lacks, the Eraser
//! greys Erase to History with an empty box, a plain click erases, and ⌥ opens an alert without an edit. Once the
//! source has the target, the box is back with its stored check.

use egui::Modifiers;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::channel_cmds::ChannelTarget;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// What is targeted, each missing from the source.
#[derive(Clone, Copy, Debug)]
enum Case {
    MaskOfAHeldLayer,
    MaskOfAMissingLayer,
    OnlyAlpha,
    SecondAlpha,
    QuickMask,
}

/// Makes the current state the history source and returns its row.
fn set_source(app: &mut PhotocraftApp) -> usize {
    let row = app.session.active().unwrap().history.past_len();
    app.run("history.setSource", json!({"state": row})).unwrap();
    row
}

/// A 64x64 document with the case's target at grey 64, which its history source lacks. The Eraser has a hard 15 px
/// brush and the background is white. Also returns the source's row.
fn app(case: Case, stored: bool) -> (Box<PhotocraftApp>, usize) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let mut source = set_source(&mut app);
    app.run("layer.new.layer", json!({})).unwrap();
    if matches!(case, Case::SecondAlpha) {
        app.run("channel.new", json!({"name": "First"})).unwrap();
    }
    if !matches!(case, Case::MaskOfAMissingLayer) {
        source = set_source(&mut app);
    }
    let (command, target, view) = match case {
        Case::MaskOfAHeldLayer | Case::MaskOfAMissingLayer => ("layer.layerMask.revealAll", json!("mask"), ChannelTarget::LayerMask),
        Case::OnlyAlpha => ("channel.new", json!({"channel": 0}), ChannelTarget::Alpha(0)),
        Case::SecondAlpha => ("channel.new", json!({"channel": 1}), ChannelTarget::Alpha(1)),
        Case::QuickMask => ("select.editInQuickMaskMode", json!("quickMask"), ChannelTarget::Composite),
    };
    app.run(command, json!({})).unwrap();
    app.session.active_mut().unwrap().channel_view.target = view;
    app.run("edit.fill", json!({"contents": "color", "color": "#404040", "target": target})).unwrap();
    // Gray targets have a colour pair of their own, so target first, then set the background.
    app.sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(&app), target, "{case:?}");
    app.session.tools.background = [1.0; 4];
    app.ui.tool = Tool::Eraser;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run(
        "tools.setBrush",
        json!({"brush": {"size": 15, "hardness": 1.0, "opacity": 1.0, "flow": 1.0, "pressureSize": false, "smoothing": {"amount": 0.0}}}),
    )
    .unwrap();
    app.ui.tool_options.erase_to_history = stored;
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    (app, source)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(2000.0, 160.0)).with_max_steps(64).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            super::members(app, ui, Tool::Eraser);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The Erase to History checkbox as the accessibility tree reads it: (enabled, checked).
fn checkbox(h: &H) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, "Erase to History");
    (!node.accesskit_node().is_disabled(), node.accesskit_node().toggled() == Some(Toggled::True))
}

/// The target's 8-bit level under the click.
fn level(app: &PhotocraftApp) -> i32 {
    let st = app.session.active().unwrap();
    let params = json!({"target": crate::canvas::paint_target(app)});
    let surface = photocraft_engine::channel_cmds::read_target_surface(&st.doc, st.active_layer, &params).unwrap();
    (surface.sample_channel(32, 32, 0) * 255.0).round() as i32
}

fn click(app: &mut PhotocraftApp, modifiers: Modifiers) {
    tool_event(app, ToolEvent::Down { x: 32.0, y: 32.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Up { x: 32.0, y: 32.0 }, modifiers);
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _receiver) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("expected an immediate reply") };
    reply
}

/// The open alerts, as the automation interface reads them.
fn alerts(app: &mut PhotocraftApp) -> Vec<Value> {
    call(app, "ui.inspect", json!({}))["result"]["dialogs"].as_array().unwrap().clone()
}

fn steps(app: &PhotocraftApp) -> (usize, String) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.current_label().to_owned())
}

#[test]
fn a_source_without_the_target_greys_the_box_erases_on_a_click_and_alerts_with_alt() {
    for (case, lacks) in [
        (Case::MaskOfAHeldLayer, "mask"),
        (Case::MaskOfAMissingLayer, "layer"),
        (Case::OnlyAlpha, "channel"),
        (Case::SecondAlpha, "channel"),
        (Case::QuickMask, "channel"),
    ] {
        for stored in [true, false] {
            let name = format!("{case:?}, stored={stored}");
            let (app, source) = app(case, stored);
            let mut h = harness(app);
            assert_eq!(checkbox(&h), (false, false), "{name}: greyed and empty");
            // The current state has the target: available, with the stored choice.
            set_source(h.state_mut());
            h.run_steps(4);
            assert_eq!(checkbox(&h), (true, stored), "{name}: the source has it now");
            h.state_mut().run("history.setSource", json!({"state": source})).unwrap();
            h.run_steps(4);
            assert_eq!(checkbox(&h), (false, false), "{name}: greyed again");
            let app = h.state_mut();
            let before = steps(app);
            click(app, Modifiers::ALT);
            let dialogs = alerts(app);
            assert_eq!(dialogs.len(), 1, "{name}: {dialogs:?}");
            let message = dialogs[0]["fields"]["message"].as_str().unwrap();
            assert!(message.contains(&format!("no matching {lacks}")), "{name}: {message}");
            assert_eq!((level(app), steps(app)), (64, before.clone()), "{name}: nothing painted");
            assert_eq!(call(app, "ui.dialog.confirm", json!({"dialog": dialogs[0]["id"]}))["ok"], true);
            click(app, Modifiers::NONE);
            assert_eq!((level(app), steps(app)), (255, (before.0 + 1, "Eraser".to_owned())), "{name}");
            assert!(alerts(app).is_empty(), "{name}");
        }
    }
}
