//! The units of the Paragraph Text Size fields (#29451): they open in the ruler unit, take typed units, and stay
//! document pixels for automation.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use photocraft_engine::prefs::Unit;
use serde_json::json;

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};

/// With percent rulers at 300 ppi a 101 px drag opens at 0.34 in, the size OK would make. A typed unit stays in its
/// field, the other field keeps the inches, and the pixels automation sets are taken as they are. An arrow press moves
/// by a tenth of an inch, and a side too small to show is not prefilled as 0.
#[test]
fn the_fields_open_in_the_ruler_unit_and_take_typed_units() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 300})).unwrap();
    app.sync_views();
    app.session.edit_prefs(|p| p.units_and_rulers.rulers = Unit::Percent);
    let units = crate::dialogs::guide_layout_ui::guide_units(&app);
    assert!(as_shown(1.0, &units) > 0.0, "OK can make the box of a 1 px side");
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
    assert!((width(&h) - 102.0).abs() < 0.01, "the prefill is the 0.34 in the field shows: {}", width(&h));
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, WIDTH, json!(101.0)).unwrap();
    h.run_steps(2);
    let mut keys = |text: &str, modifiers: Modifiers, key: Key| {
        if !text.is_empty() {
            h.event(Event::Text(text.into()));
            h.run_steps(2);
        }
        h.key_press_modifiers(modifiers, key);
        h.run_steps(4);
        // OK takes the dialog away.
        h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|dialog| dialog.fields().number(WIDTH))
    };
    // The dialog opens with Width focused, and a field that takes the focus has its text selected.
    assert_eq!(keys("", Modifiers::NONE, Key::Tab), Some(101.0), "leaving the field without an edit keeps the pixels automation set");
    keys("", Modifiers::SHIFT, Key::Tab);
    let stepped = keys("", Modifiers::NONE, Key::ArrowUp).expect("the dialog is still open");
    assert!(stepped > 101.0 && stepped < 150.0, "one press moves less than half an inch: {stepped}");
    let typed = keys("1cm", Modifiers::NONE, Key::Tab).expect("the dialog is still open");
    assert!((typed - 118.11).abs() < 0.01, "automation reads the typed length in pixels: {typed}");
    keys("2", Modifiers::SHIFT, Key::Tab);
    keys("3", Modifiers::NONE, Key::Enter);
    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("OK starts the edit").layer;
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(text) = &doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("not a type layer") };
    let photocraft_doc::text::TextShape::Box { width, height, .. } = text.shape else { panic!("not paragraph text") };
    assert!((width - 354.33).abs() < 0.01 && (height - 600.0).abs() < 0.01, "3 cm by 2 in: {width} x {height}");
}
