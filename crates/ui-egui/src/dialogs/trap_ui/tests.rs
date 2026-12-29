use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{ColorMode, Document, Layer, SampleType, Size};
use photocraft_geom::Rect;

use super::*;
use crate::dialogs::testing;

fn ink_document() -> Document {
    let mut doc = Document::new("Press", Size::new(32, 8), ColorMode::Cmyk, SampleType::U8);
    doc.resolution_dpi = 144.0;
    let mut layer = Layer::raster("Inks", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    surface.fill_rect(Rect::new(0, 0, 16, 8), &[1.0, 0.0, 0.0, 0.0, 1.0]);
    surface.fill_rect(Rect::new(16, 0, 32, 8), &[0.0, 1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(layer);
    doc
}

fn source() -> Box<PhotocraftApp> {
    let doc = ink_document();
    let mut session = photocraft_engine::Session::new();
    session.add_document(doc, None);
    PhotocraftApp::new(session, crate::Services::default())
}

fn invoke(app: &mut PhotocraftApp, params: Value) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, params).unwrap()
}

fn dialog(app: &mut PhotocraftApp) -> DialogId {
    let reply = invoke(app, json!({}));
    let id = app.framework.dialogs.get::<TrapDialog>().unwrap().id();
    assert_eq!(reply["dialog"], id.value().to_string());
    id
}

fn set(app: &mut PhotocraftApp, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    let id = app.framework.dialogs.get::<TrapDialog>().unwrap().id();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

fn fields(app: &PhotocraftApp) -> Value {
    app.framework.dialogs.get::<TrapDialog>().unwrap().json_fields().unwrap()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn magenta(app: &PhotocraftApp) -> f32 {
    app.session.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(15, 2, 16, 3))[1]
}

#[test]
fn only_ok_spreads_ink_and_remembers_the_shown_units_until_a_later_script() {
    let mut app = source();
    let before = steps(&app);
    let id = dialog(&mut app);
    assert_eq!(fields(&app), json!({"unit": "px", "width": 1.0}));
    set(&mut app, "unit", json!("mm"));
    set(&mut app, "width", json!(1.5));
    assert_eq!(magenta(&app), 0.0);
    assert_eq!(steps(&app), before);
    testing::confirm(&mut app, id).unwrap();
    assert!(magenta(&app) > 0.5);
    assert_eq!(steps(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Trap"));
    let (command, params) = app.session.journal.last().unwrap();
    assert_eq!(command, COMMAND);
    assert!((params["width"].as_f64().unwrap() - 1.5 * 144.0 / 25.4).abs() < 1e-9);

    let id = dialog(&mut app);
    assert_eq!(fields(&app), json!({"unit": "mm", "width": 1.5}));
    set(&mut app, "unit", json!("pt"));
    set(&mut app, "width", json!(9));
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(steps(&app), before + 1);
    assert_eq!(last_width(&app), Unit::Mm.width(1.5));

    app.session.execute(COMMAND, json!({"width": 2.5})).unwrap();
    let id = dialog(&mut app);
    assert_eq!(fields(&app), json!({"unit": "px", "width": 3.0}));
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(invoke(&mut app, json!({"width": 5}))["width"], 5);
    assert_eq!(last_width(&app), Unit::Px.width(5.0));
}

#[test]
fn multichannel_trap_edits_process_inks_without_a_selected_layer() {
    let mut app = source();
    app.run("image.mode.multichannel", json!({})).unwrap();
    if app.session.active().unwrap().active_layer.is_some() {
        app.run("select.deselectLayers", json!({})).unwrap();
    }
    assert!(app.session.active().unwrap().active_layer.is_none());
    let magenta = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        let ink = doc.channels.iter().find(|channel| channel.name == "Magenta" && channel.spot.is_some()).unwrap();
        ink.surface.read_region(Rect::new(15, 2, 16, 3))[0]
    };
    let before = steps(&app);
    assert_eq!(magenta(&app), 0.0);

    let id = dialog(&mut app);
    set(&mut app, "width", json!(2));
    assert_eq!(magenta(&app), 0.0);
    assert_eq!(steps(&app), before);
    testing::confirm(&mut app, id).unwrap();
    assert!(magenta(&app) > 0.0);
    assert_eq!(steps(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Trap"));
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(magenta(&app), 0.0);
}

#[test]
fn switch_keeps_the_number_and_only_ok_converts_points() {
    let mut app = source();
    let id = dialog(&mut app);
    set(&mut app, "width", json!(999));
    assert_eq!(fields(&app)["width"], 10.0);
    set(&mut app, "unit", json!("pt"));
    assert_eq!(fields(&app)["width"], 9.99);
    set(&mut app, "unit", json!("mm"));
    assert_eq!(fields(&app)["width"], 3.53);
    set(&mut app, "unit", json!("px"));
    assert_eq!(fields(&app)["width"], 4.0);
    set(&mut app, "unit", json!("pt"));
    set(&mut app, "width", json!(0));
    assert_eq!(fields(&app)["width"], 0.01);
    set(&mut app, "width", json!(1.005));
    assert_eq!(fields(&app)["width"], 1.01);
    set(&mut app, "width", json!(2.345));
    assert_eq!(fields(&app)["width"], 2.35);
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.journal.last().unwrap().1["width"], 4.7);
}

#[test]
fn widths_that_round_to_zero_keep_the_draft_without_an_edit() {
    let mut app = source();
    invoke(&mut app, json!({"width": 3}));
    let before = steps(&app);
    let journal = app.session.journal.len();
    let ink = magenta(&app);
    let id = dialog(&mut app);
    for unit in ["pt", "mm"] {
        set(&mut app, "unit", json!(unit));
        set(&mut app, "width", json!(0.01));
        assert!(testing::confirm(&mut app, id).unwrap_err().contains("zero pixels"));
        assert_eq!(fields(&app), json!({"unit": unit, "width": 0.01}));
        assert_eq!(steps(&app), before);
        assert_eq!(app.session.journal.len(), journal);
        assert_eq!(magenta(&app), ink);
        assert_eq!(last_width(&app), Unit::Px.width(3.0));
    }
    set(&mut app, "unit", json!("pt"));
    set(&mut app, "width", json!(0.25)); // Half a pixel at 144 ppi rounds up.
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(steps(&app), before + 1);
    assert_eq!(last_width(&app), Unit::Pt.width(0.25));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_control_ok_checks_the_converted_width_and_can_retry_after_refusal() {
    let mut app = source();
    let before = steps(&app);
    let id = dialog(&mut app);
    set(&mut app, "unit", json!("pt"));
    set(&mut app, "width", json!(2));
    app.services.automation_command = Some(Box::new(|command, params| {
        if command == COMMAND && params["width"] == 4.0 {
            return Err(photocraft_engine::EngineError::Other("Trap denied".into()));
        }
        Ok(())
    }));
    let ctx = app.ctx().clone();
    let (request, _rx) = crate::control::ControlRequest::new("ui.dialog.confirm", json!({"dialog": id.value().to_string()}));
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate refusal") };
    assert_eq!(reply["ok"], false);
    assert!(reply["error"].as_str().unwrap().contains("Trap denied"));
    assert_eq!(fields(&app), json!({"unit": "pt", "width": 2.0}));
    assert_eq!(steps(&app), before);
    assert_eq!(trap_count(&app), 0);
    assert_eq!(magenta(&app), 0.0);
    set(&mut app, "width", json!(3));
    testing::confirm(&mut app, id).unwrap();
    assert_eq!(steps(&app), before + 1);
    assert_eq!(trap_count(&app), 1);
    assert!(!app.dialog_open());
}

/// A confirmation is queued before the command runs. The idle-dialog close
/// path must not discard its answer, even if the bound document is gone.
#[test]
fn a_pending_ok_gets_a_refusal_before_the_closed_target_is_discarded() {
    let mut app = source();
    let id = dialog(&mut app);
    set(&mut app, "width", json!(5));
    let ctx = app.ctx().clone();
    let journal = app.session.journal.len();
    let window = app.framework.dialogs.get_mut_by_id::<TrapDialog>(id).unwrap();
    assert!(window.confirm(&ctx).is_none());
    assert!(window.held.is_waiting());

    app.session.close(0).unwrap();
    take(&mut app, &ctx);
    let answered = app.framework.dialogs.get_mut_by_id::<TrapDialog>(id).unwrap();
    assert!(matches!(answered.held_state(), Some(HeldOk::Refused(_))));
    assert_eq!(app.session.journal.len(), journal);
    assert_eq!(trap_count(&app), 0);
    assert_eq!(last_width(&app), Unit::Px.width(1.0));

    take(&mut app, &ctx);
    assert!(!app.dialog_open());
}

#[test]
fn switching_to_another_eligible_document_cannot_redirect_a_pending_ok() {
    let mut app = source();
    let id = dialog(&mut app);
    set(&mut app, "width", json!(3));
    let ctx = app.ctx().clone();
    let first = app.session.active().unwrap().doc.id;
    let window = app.framework.dialogs.get_mut_by_id::<TrapDialog>(id).unwrap();
    assert!(window.confirm(&ctx).is_none());
    assert!(window.held.is_waiting());

    app.session.add_document(ink_document(), None);
    assert_ne!(app.session.active().unwrap().doc.id, first);
    assert!(target(&app).is_ok(), "the replacement is a valid Trap target on its own");
    let journal = app.session.journal.len();
    let before = steps(&app);
    take(&mut app, &ctx);
    let answered = app.framework.dialogs.get_mut_by_id::<TrapDialog>(id).unwrap();
    assert!(matches!(answered.held_state(), Some(HeldOk::Refused(reason)) if reason.as_str().contains("target changed")));
    assert_eq!(steps(&app), before);
    assert_eq!(app.session.journal.len(), journal);
    assert_eq!(magenta(&app), 0.0);
    assert_eq!(trap_count(&app), 0);
    assert_eq!(last_width(&app), Unit::Px.width(1.0));
    testing::cancel(&mut app, id).unwrap();
}

#[test]
fn a_late_ok_cannot_answer_a_reopened_dialog_and_closing_its_document_cancels_it() {
    let mut app = source();
    let old = dialog(&mut app);
    testing::cancel(&mut app, old).unwrap();
    let current = dialog(&mut app);
    set(&mut app, "width", json!(5));
    let before = steps(&app);
    assert!(testing::confirm(&mut app, old).is_err());
    assert_eq!(fields(&app)["width"], 5.0);
    assert_eq!(steps(&app), before);
    app.session.close(0).unwrap();
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    assert!(!app.dialog_open());
    assert!(testing::confirm(&mut app, current).is_err());
    assert_eq!(trap_count(&app), 0);
    assert_eq!(last_width(&app), Unit::Px.width(1.0));
}

#[test]
fn a_replaced_target_or_locked_layer_cannot_take_the_edit() {
    let mut app = source();
    let id = dialog(&mut app);
    set(&mut app, "width", json!(7));
    app.run("layer.new.layer", json!({})).unwrap();
    let before = steps(&app);
    assert!(testing::confirm(&mut app, id).unwrap_err().contains("target changed"));
    assert_eq!(fields(&app)["width"], 7.0);
    testing::cancel(&mut app, id).unwrap();
    assert_eq!(steps(&app), before);
    assert_eq!(last_width(&app), Unit::Px.width(1.0));
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, COMMAND, Value::Null).is_err());
    assert!(!app.dialog_open());
}

#[test]
fn removing_an_earlier_unrelated_entry_preserves_units_but_a_later_script_wins() {
    let mut app = source();
    let prior = app.session.journal.len();
    app.session.journal.push(("type.edit".into(), json!({})));
    let id = dialog(&mut app);
    set(&mut app, "unit", json!("pt"));
    set(&mut app, "width", json!(2));
    testing::confirm(&mut app, id).unwrap();
    app.session.journal.remove(prior);
    assert_eq!(last_width(&app), Unit::Pt.width(2.0));
    app.session.execute(COMMAND, json!({"width": 4})).unwrap();
    assert_eq!(last_width(&app), Unit::Px.width(4.0));
}

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let app = source();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 700.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    invoke(h.state_mut(), Value::Null);
    h.run_steps(5);
    h
}

#[test]
fn opening_selection_tab_steps_and_escape_leave_the_document_untouched() {
    let _shared = crate::i18n::lock_shared_number_format();
    let mut h = harness();
    let before = steps(h.state());
    assert!(h.get_by_role_and_label(Role::SpinButton, "Width").is_focused());
    assert!(h.query_by_role(Role::CheckBox).is_none());
    let mark = Env::of_root(&h.ctx).units().reader(None).decimal_separator();
    h.event(Event::Text(format!("2{mark}5")));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert_eq!(fields(h.state())["width"], 3.0);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Width unit").is_focused());
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(fields(h.state())["width"], 10.0);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(fields(h.state())["width"], 9.0);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!h.state().dialog_open());
    assert_eq!(steps(h.state()), before);
    assert_eq!(magenta(h.state()), 0.0);
    assert_eq!(last_width(h.state()), Unit::Px.width(1.0));
}

#[test]
fn letters_keep_the_old_width_and_the_wrong_decimal_mark_uses_the_minimum() {
    let _shared = crate::i18n::lock_shared_number_format();
    let mut h = harness();
    let mark = Env::of_root(&h.ctx).units().reader(None).decimal_separator();
    let other = if mark == ',' { '.' } else { ',' };
    for (typed, expected) in [("7".to_owned(), 7.0), ("abc".to_owned(), 7.0), (format!("2{other}5"), 1.0)] {
        h.get_by_role_and_label(Role::SpinButton, "Width").click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run_steps(1);
        h.event(Event::Text(typed));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!(fields(h.state())["width"], expected);
    }
}

#[test]
fn fractional_steps_and_enter_apply_the_displayed_width_once() {
    let _shared = crate::i18n::lock_shared_number_format();
    let mut h = harness();
    let before = steps(h.state());
    h.get_by_role_and_label(Role::ComboBox, "Width unit").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, "Millimeters").click();
    h.run_steps(3);
    assert_eq!(fields(h.state())["unit"], "mm");
    h.get_by_role_and_label(Role::SpinButton, "Width").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    let mark = Env::of_root(&h.ctx).units().reader(None).decimal_separator();
    h.event(Event::Text(format!("2{mark}35")));
    h.run_steps(2);
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(fields(h.state())["width"], 2.36);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.run_steps(2);
    assert_eq!(fields(h.state())["width"], 2.46);
    // An installed automation policy does not gate an ordinary keyboard OK.
    h.state_mut().services.automation_command = Some(Box::new(|_, _| Err(photocraft_engine::EngineError::Other("automation only".into()))));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(!h.state().dialog_open());
    assert_eq!(steps(h.state()), before + 1);
    assert_eq!(last_width(h.state()), Unit::Mm.width(2.46));
}
