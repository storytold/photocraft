//! #27621: the line under the Clone Source panel's five buttons says only where the current slot's source is: the
//! document and layer, just the document when it has one layer, and nothing without a source.

use egui::accesskit::Role;
use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Clone Source panel with the Clone Stamp, over the one-layer document "second" and then "oracle", which has the
/// layers "Background" and "Retouch"; "oracle" is active.
fn panel() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["second", "oracle"] {
        app.run("file.new", json!({"width": 64, "height": 64, "name": name})).unwrap();
    }
    app.run("layer.new.layer", json!({"name": "Retouch"})).unwrap();
    app.ui.tool = Tool::CloneStamp;
    crate::paint_mouse::sync_tool_brush(&mut app);
    let mut h = Harness::builder().with_size(vec2(400.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::preset_panels::clone_source_panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The source set by an Alt-click in the active document.
fn alt_click(h: &mut H) {
    let app = h.state_mut();
    tool_event(app, ToolEvent::Down { x: 40.0, y: 20.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(app, ToolEvent::Up { x: 40.0, y: 20.0 }, Modifiers::ALT);
    h.run_steps(3);
}

fn activate(h: &mut H, document: usize) {
    assert!(h.state_mut().session.set_active(document));
    h.run_steps(3);
}

/// The text between the row of source buttons and the first field, `None` when there is none.
fn line(h: &H) -> Option<String> {
    let top = h.query_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some("5")).expect("the fifth source button").rect().bottom();
    let bottom = h.get_by_label("Transform").rect().top();
    let between: Vec<String> = h
        .query_all_by_role(Role::Label)
        .filter(|n| n.rect().top() >= top && n.rect().bottom() <= bottom)
        .filter_map(|n| n.accesskit_node().value().or_else(|| n.accesskit_node().label()))
        .collect();
    assert!(between.len() <= 1, "{between:?}");
    between.into_iter().next()
}

#[test]
fn a_slot_without_a_source_shows_no_text() {
    let h = panel();
    assert_eq!(line(&h), None);
}

#[test]
fn a_source_in_a_document_with_several_layers_names_document_and_layer() {
    let mut h = panel();
    alt_click(&mut h);
    assert_eq!(line(&h).as_deref(), Some("oracle : Retouch"));
}

#[test]
fn a_source_in_a_document_with_one_layer_names_only_the_document() {
    let mut h = panel();
    activate(&mut h, 0);
    alt_click(&mut h);
    assert_eq!(line(&h).as_deref(), Some("second"));
    // The layers of the source's document count, not those of the active one.
    activate(&mut h, 1);
    assert_eq!(line(&h).as_deref(), Some("second"));
}

#[test]
fn each_slot_shows_its_own_text() {
    let mut h = panel();
    alt_click(&mut h);
    h.state_mut().run("cloneSource.select", json!({"index": 1})).unwrap();
    activate(&mut h, 0);
    alt_click(&mut h);
    for (slot, text) in [(0, Some("oracle : Retouch")), (2, None), (1, Some("second"))] {
        h.state_mut().run("cloneSource.select", json!({"index": slot})).unwrap();
        h.run_steps(3);
        assert_eq!(line(&h).as_deref(), text, "slot {}", slot + 1);
    }
}

/// Not measured: the text follows the document as it is now, and a group makes it one of several layers.
#[test]
fn the_text_follows_the_layers_the_document_has_now() {
    let mut h = panel();
    activate(&mut h, 0);
    h.state_mut().run("layer.new.layer", json!({"name": "Dust"})).unwrap();
    alt_click(&mut h);
    assert_eq!(line(&h).as_deref(), Some("second : Dust"));
    h.state_mut().run("layer.new.groupFromLayers", json!({})).unwrap();
    let background = h.state().session.active().unwrap().doc.layers.iter().find(|l| !l.is_group()).unwrap().id.0;
    h.state_mut().run("layer.delete", json!({"layer": background})).unwrap();
    h.run_steps(3);
    assert_eq!(line(&h).as_deref(), Some("second : Dust"), "the group is the only top-level item");
}

/// A source whose layer or document is gone keeps the text it had before.
#[test]
fn a_deleted_layer_and_a_closed_document_keep_their_text() {
    let mut h = panel();
    alt_click(&mut h);
    h.state_mut().run("layer.delete", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(line(&h).as_deref(), Some("Source: set"));
    h.state_mut().session.close(1).unwrap();
    h.run_steps(3);
    // No text once closing a document empties the slots set in it (#27622).
    let text = line(&h);
    assert!(matches!(text.as_deref(), None | Some("Source: document closed")), "{text:?}");
}
