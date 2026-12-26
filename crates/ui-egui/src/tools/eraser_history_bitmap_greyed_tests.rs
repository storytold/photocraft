//! #27167: in a Bitmap document whose history source is in another colour mode the Eraser greys Erase to History and a
//! stroke erases. Every other converted document keeps the box available and refuses the stroke with an alert.

use egui::Modifiers;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::history_source::ERASER_MODE_MISMATCH;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const TO_BITMAP: [(&str, &str); 2] = [("image.mode.grayscale", "{}"), ("image.mode.bitmap", r#"{"method": "threshold"}"#)];

/// A black 120x80 document made in `mode`, its history source a snapshot of that state, then converted by `steps`.
fn app(mode: &str, steps: &[(&str, &str)], stored: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 120, "height": 80, "mode": mode, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    let snapshot = app.run("history.newSnapshot", json!({"name": "Source"})).unwrap()["snapshot"].as_u64().unwrap();
    app.run("history.setSource", json!({"snapshot": snapshot})).unwrap();
    for (command, params) in steps {
        app.run(command, serde_json::from_str(params).unwrap()).unwrap();
    }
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
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(2000.0, 160.0))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// The Erase to History checkbox as the accessibility tree reads it: (enabled, checked).
fn checkbox(h: &H) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, "Erase to History");
    (!node.accesskit_node().is_disabled(), node.accesskit_node().toggled() == Some(Toggled::True))
}

/// The red level under the stroke: 0 is the document's black, 1 the background colour's white.
fn level(app: &PhotocraftApp) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(60, 40)[0]
}

fn stroke(app: &mut PhotocraftApp, modifiers: Modifiers) {
    tool_event(app, ToolEvent::Down { x: 50.0, y: 40.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Move { x: 70.0, y: 40.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Up { x: 70.0, y: 40.0 }, modifiers);
}

/// The open alerts' messages, as the automation interface reads them.
fn alerts(app: &mut PhotocraftApp) -> Vec<String> {
    let ctx = app.ctx().clone();
    let (request, _receiver) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("expected an immediate reply") };
    let dialogs = reply["result"]["dialogs"].as_array().cloned().unwrap_or_default();
    dialogs.iter().map(|d| d["fields"]["message"].as_str().unwrap_or_default().to_owned()).collect()
}

/// `modifiers` stroke that is refused with the mode alert, leaving pixels and History alone.
fn assert_refused(app: &mut PhotocraftApp, modifiers: Modifiers, case: &str) {
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    stroke(app, modifiers);
    assert_eq!(alerts(app), [ERASER_MODE_MISMATCH], "{case}");
    assert_eq!(app.session.active().unwrap().doc, before, "{case}: nothing painted");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{case}: no History step");
}

#[test]
fn a_converted_bitmap_greys_the_box_and_undo_back_to_rgb_frees_it() {
    for stored in [true, false] {
        let mut h = harness(app("rgb", &TO_BITMAP, stored));
        assert_eq!(checkbox(&h), (false, stored), "stored={stored}: greyed, the mark as stored");
        for _ in TO_BITMAP {
            h.state_mut().run("edit.undo", json!({})).unwrap();
        }
        h.run_steps(4);
        assert_eq!(checkbox(&h), (true, stored), "stored={stored}: available again in RGB");
        assert_eq!(h.state().ui.tool_options.erase_to_history, stored);
    }
}

#[test]
fn a_stroke_in_a_converted_bitmap_erases_in_every_eraser_mode() {
    for mode in ["brush", "pencil", "block"] {
        for stored in [true, false] {
            let mut app = app("rgb", &TO_BITMAP, stored);
            app.ui.tool_options.eraser_mode = mode.into();
            let steps = app.session.active().unwrap().history.past_len();
            assert!(level(&app) < 0.01);
            stroke(&mut app, Modifiers::NONE);
            assert!(level(&app) > 0.99, "{mode}, stored={stored}: erased to the background colour");
            assert!(alerts(&mut app).is_empty(), "{mode}, stored={stored}");
            let st = app.session.active().unwrap();
            assert_eq!(st.history.past_len(), steps + 1);
            assert_eq!(st.history.entries().last().map(String::as_str), Some("Eraser"));
            assert_eq!(app.ui.tool_options.erase_to_history, stored);
        }
    }
}

#[test]
fn alt_in_a_converted_bitmap_is_refused_with_the_mode_alert() {
    for stored in [true, false] {
        assert_refused(&mut app("rgb", &TO_BITMAP, stored), Modifiers::ALT, &format!("stored={stored}"));
    }
}

#[test]
fn other_converted_modes_keep_the_box_and_the_alert() {
    for command in ["image.mode.grayscale", "image.mode.indexedColor", "image.mode.cmyk", "image.mode.lab"] {
        let mut h = harness(app("rgb", &[(command, "{}")], true));
        assert_eq!(checkbox(&h), (true, true), "{command}");
        assert_refused(h.state_mut(), Modifiers::NONE, command);
    }
}

#[test]
fn a_document_created_as_bitmap_still_restores_from_its_source() {
    let white: Value = json!({"contents": "color", "color": "#ffffff"});
    let mut app = app("bitmap", &[("edit.fill", &white.to_string())], true);
    assert!(level(&app) > 0.99);
    stroke(&mut app, Modifiers::NONE);
    assert!(level(&app) < 0.01, "the source's black is back");
    assert!(alerts(&mut app).is_empty());
    assert_eq!(checkbox(&harness(app)), (true, true));
}
