//! The units of the Paragraph Text Size fields (#29451): they open in the ruler unit, take typed units, and stay
//! document pixels for automation.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use photocraft_engine::prefs::Unit;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

/// With inch rulers a 101 px drag opens at 1.4 in, the size OK makes; a typed unit and a bare number in the ruler unit
/// both size the box, and the pixels automation sets are taken as they are.
#[test]
fn the_fields_open_in_the_ruler_unit_and_take_typed_units() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
    app.sync_views();
    app.session.edit_prefs(|p| p.units_and_rulers.rulers = Unit::Inches);
    app.ui.tool = crate::state::Tool::Type;
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Move { x: 111.0, y: 60.0, pressure: 1.0 }, Modifiers::ALT);
    tool_event(&mut app, ToolEvent::Up { x: 111.0, y: 60.0 }, Modifiers::ALT);
    let id = app.framework.dialogs.open_dialogs()[0].id;

    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let width =
        |h: &Harness<'static, Box<PhotocraftApp>>| h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().number(WIDTH).unwrap();
    assert!((width(&h) - 100.8).abs() < 0.01, "the prefill is the 1.4 in the field shows: {}", width(&h));
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, WIDTH, json!(101.0)).unwrap();
    h.run_steps(2);
    assert_eq!(width(&h), 101.0, "automation sets pixels, whatever the field shows");

    // The dialog opens with Width focused and its text selected, and Tab selects Height's.
    h.event(Event::Text("1cm".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(3);
    h.event(Event::Text("2".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("OK starts the edit").layer;
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(text) = &doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("not a type layer") };
    let photocraft_doc::text::TextShape::Box { width, height, .. } = text.shape else { panic!("not paragraph text") };
    assert!((width - 28.35).abs() < 0.01 && (height - 144.0).abs() < 0.01, "1 cm by a bare 2, in the ruler's inches: {width} x {height}");
}
