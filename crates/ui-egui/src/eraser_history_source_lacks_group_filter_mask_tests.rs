//! #28514: with a group mask or a smart filter mask targeted that the history source lacks, the Eraser greys Erase to
//! History with an empty box, a plain click erases, and ⌥ opens an alert without an edit.

use egui::Modifiers;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const NO_LAYER: &str = "Cannot erase to history because the source history state has no matching layer.";
const NO_MASK: &str = "Cannot erase to history because the source history state has no matching mask.";

type H = Harness<'static, Box<PhotocraftApp>>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Background,
    MaskDeleted,
    /// A filter mask is stored only once painted: this source has the filter, its mask was never painted.
    NeverPainted,
    MaskHeld,
}

fn set_source(app: &mut PhotocraftApp) {
    let row = app.session.active().unwrap().history.past_len();
    app.run("history.setSource", json!({"state": row})).unwrap();
}

/// A 64x64 document with a group (or, `filter`, a smart object with a smart filter) whose targeted mask is grey 64
/// and whose history source is `source`. The Eraser has a hard 15 px brush and the background is grey 200.
fn app(filter: bool, source: Source, stored: bool) -> Box<PhotocraftApp> {
    let target = if filter { "filterMask" } else { "mask" };
    let fill = |app: &mut PhotocraftApp, color: &str| {
        app.run("edit.fill", json!({"contents": "color", "color": color, "target": target})).unwrap();
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    if source == Source::Background {
        set_source(&mut app);
    }
    if filter {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        if source == Source::NeverPainted {
            // The filter command now brings a white mask, so the filter is pushed straight onto the smart object: this
            // source has the filter and no mask, and no state ever held one.
            app.session
                .edit("Filter without a mask", |doc, active| {
                    let id = active.ok_or(photocraft_engine::EngineError::NoDocument)?;
                    if let Some(photocraft_doc::LayerContent::Smart(sm)) = doc.layer_mut(id).map(|l| &mut l.content) {
                        sm.smart_filters.push(photocraft_doc::SmartFilter {
                            command: "filter.blur.gaussianBlur".into(),
                            params: json!({"radius": 1}),
                            blend: photocraft_doc::BlendMode::Normal,
                            opacity: 1.0,
                            visible: true,
                        });
                    }
                    Ok(())
                })
                .unwrap();
        } else {
            app.run("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
        }
    } else {
        app.run("layer.new.group", json!({})).unwrap();
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    match source {
        Source::Background => {}
        Source::NeverPainted => set_source(&mut app),
        Source::MaskHeld => {
            fill(&mut app, "#ffffff");
            set_source(&mut app);
        }
        Source::MaskDeleted => {
            fill(&mut app, "#ffffff");
            app.run(if filter { "layer.smartFilter.deleteFilterMask" } else { "layer.layerMask.delete" }, json!({})).unwrap();
            set_source(&mut app);
            if !filter {
                app.run("layer.layerMask.revealAll", json!({})).unwrap();
            }
        }
    }
    fill(&mut app, "#404040");
    let id = app.session.active().unwrap().active_layer.unwrap();
    if filter {
        app.ui.filter_mask_target = Some(id.0);
    } else {
        app.ui.mask_target = true;
    }
    // Mask targets have a colour pair of their own, so target first, then set the background.
    app.sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(&app), json!(target));
    app.session.tools.background = [200.0 / 255.0, 200.0 / 255.0, 200.0 / 255.0, 1.0];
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
    app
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

/// The targeted mask's 8-bit level under the click.
fn level(app: &PhotocraftApp, filter: bool) -> i32 {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let mask = photocraft_engine::mask_view_cmds::viewed_mask(layer, filter).unwrap();
    (mask.surface.sample_channel(32, 32, 0) * 255.0).round() as i32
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
fn a_source_without_the_mask_greys_the_box_erases_on_a_click_and_alerts_with_alt() {
    for (filter, source, message) in [
        (false, Source::Background, NO_LAYER),
        (false, Source::MaskDeleted, NO_MASK),
        (true, Source::Background, NO_MASK),
        (true, Source::MaskDeleted, NO_MASK),
    ] {
        for stored in [true, false] {
            let case = format!("filter={filter}, {source:?}, stored={stored}");
            let mut h = harness(app(filter, source, stored));
            assert_eq!(checkbox(&h), (false, false), "{case}: greyed and empty");
            let app = h.state_mut();
            let before = steps(app);
            click(app, Modifiers::ALT);
            let dialogs = alerts(app);
            assert_eq!(dialogs.len(), 1, "{case}: {dialogs:?}");
            assert_eq!(dialogs[0]["fields"]["message"], message, "{case}");
            assert_eq!((level(app, filter), steps(app)), (64, before.clone()), "{case}: nothing painted");
            assert_eq!(call(app, "ui.dialog.confirm", json!({"dialog": dialogs[0]["id"]}))["ok"], true);
            click(app, Modifiers::NONE);
            assert_eq!((level(app, filter), steps(app)), (200, (before.0 + 1, "Eraser".to_owned())), "{case}");
            assert!(alerts(app).is_empty(), "{case}");
            assert_eq!(app.ui.tool_options.erase_to_history, stored, "{case}: the stored option stays");
        }
    }
}

#[test]
fn a_source_with_the_mask_restores_it_and_one_never_painted_stays_refused() {
    for filter in [false, true] {
        let mut h = harness(app(filter, Source::MaskHeld, true));
        assert_eq!(checkbox(&h), (true, true), "filter={filter}");
        let app = h.state_mut();
        click(app, Modifiers::NONE);
        assert_eq!((level(app, filter), steps(app).1.as_str()), (255, "History Eraser"), "filter={filter}");
    }
    // Not measured, so as before: the box stays and the command refuses.
    let mut h = harness(app(true, Source::NeverPainted, true));
    assert_eq!(checkbox(&h), (true, true));
    let app = h.state_mut();
    let before = steps(app);
    click(app, Modifiers::NONE);
    assert_eq!((level(app, true), steps(app)), (64, before));
}
