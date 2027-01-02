//! The Justification dialog (#29164) through its panel menu row, its control-channel fields and typed text.

use craft::ui::dialog::HostedAlert;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::super::paragraph_menu_ui::ParagraphMenuCommand;
use super::*;
use crate::new_layer_ui::testing::{fields, top};
use crate::tools::type_tool::text_layer;

const WORD: [&str; 3] = SPACINGS[0].fields;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app
}

/// A two-paragraph type layer.
fn text(app: &mut PhotocraftApp) -> LayerId {
    let made = app.run("type.create", json!({"text": "First\nSecond", "x": 40, "y": 80})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// Opens the dialog from the Paragraph panel's menu.
fn open_dialog(app: &mut PhotocraftApp) -> DialogId {
    let entry = crate::panels::registry::entry("paragraph").unwrap();
    let command = CommandRef::from(ParagraphMenuCommand::Justification);
    assert!((entry.rows)(app).iter().any(|row| matches!(row, PanelRow::Command(shown) if *shown == command)));
    let ctx = app.ctx().clone();
    assert_eq!((entry.run)(app, &ctx, &command), crate::panels::registry::PanelRun::Handled);
    top(app)
}

/// Sets `field` through the control surface.
fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: impl Into<Value>) -> Result<(), String> {
    let ctx = app.ctx().clone();
    crate::new_layer_ui::testing::set(app, id, field, value.into())?;
    crate::dialogs::take_results(app, &ctx);
    Ok(())
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn word(app: &PhotocraftApp, id: DialogId) -> [f64; 3] {
    WORD.map(|key| fields(app, id).number(key).unwrap())
}

/// Each paragraph's word spacing and auto leading, in percent.
fn percents(t: &photocraft_doc::TextLayer) -> Vec<([i64; 3], i64)> {
    let whole = |v: f64| v.round() as i64;
    let runs = t.paragraph_runs();
    let mut start = 0;
    // Neighbours with the same style share a run.
    let styles = t.text.split('\n').map(|paragraph| {
        let (mut end, at) = (0, start);
        start += paragraph.len() + 1;
        &runs.iter().find(|run| (end += run.len, at < end).1).or(runs.last()).unwrap().style
    });
    styles.map(|p| (SPACINGS[0].percents(p).map(whole), whole(f64::from(p.auto_leading) * 100.0))).collect()
}

fn stored(app: &PhotocraftApp, id: LayerId) -> Vec<([i64; 3], i64)> {
    percents(text_layer(&app.session.active().unwrap().doc, id).unwrap())
}

fn history(app: &PhotocraftApp) -> (usize, String) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.entries().last().map(|name| name.to_string()).unwrap_or_default())
}

#[test]
fn ok_sets_every_paragraph_of_the_selected_layers_in_one_step_and_a_blank_auto_leading_stays() {
    let mut app = new_app();
    let layers = [text(&mut app), text(&mut app)];
    app.run("type.setStyle", json!({"layer": layers[1].0, "range": [0, 1], "autoLeading": 150})).unwrap();
    app.run("layer.select", json!({"layer": layers[0].0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": layers[1].0, "mode": "add"})).unwrap();
    let before = history(&app).0;

    let id = open_dialog(&mut app);
    assert!(fields(&app, id).is_mixed(AUTO_LEADING));
    // Desired follows a limit that passes it, and does not come back.
    set(&mut app, id, WORD[0], 110).unwrap();
    assert_eq!(word(&app, id), [110.0, 110.0, 133.0]);
    set(&mut app, id, WORD[0], 70).unwrap();
    set(&mut app, id, WORD[2], 90).unwrap();
    assert_eq!(word(&app, id), [70.0, 90.0, 90.0]);
    assert!(set(&mut app, id, WORD[0], 91).is_err(), "above the row's maximum");
    set(&mut app, id, "letterMaximum", 40).unwrap();
    set(&mut app, id, "glyphMinimum", 90).unwrap();
    ok(&mut app, id);

    assert_eq!(history(&app), (before + 1, "Set Paragraph Style".to_owned()));
    assert_eq!(stored(&app, layers[0]), [([70, 90, 90], 120), ([70, 90, 90], 120)]);
    assert_eq!(stored(&app, layers[1]), [([70, 90, 90], 150), ([70, 90, 90], 120)]);
    let runs = text_layer(&app.session.active().unwrap().doc, layers[1]).unwrap().paragraph_runs();
    let others: Vec<_> = runs.iter().map(|run| (run.style.letter_spacing, run.style.glyph_scaling)).collect();
    assert_eq!(others, [(SpacingRange::new(0.0, 0.0, 0.4), SpacingRange::new(0.9, 1.0, 1.0)); 2]);
}

#[test]
fn an_edit_previews_and_changes_only_the_carets_paragraph() {
    let mut app = new_app();
    let id = text(&mut app);
    app.ui.tool = crate::state::Tool::Type;
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the layer is edited");
    (ed.caret, ed.anchor) = (8, 8);
    let (before, untouched) = (history(&app).0, stored(&app, id));
    let changed = vec![untouched[0], ([80, 120, 133], 120)];

    let shown = |app: &mut PhotocraftApp| crate::type_font_preview::display_doc(app, 0).map(|(doc, _)| percents(text_layer(&doc, id).unwrap()));
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, WORD[1], 120).unwrap();
    assert_eq!(shown(&mut app).as_ref(), Some(&changed), "the canvas previews the dialog");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(shown(&mut app), None, "Cancel ends the preview");
    assert_eq!((history(&app).0, stored(&app, id)), (before, untouched.clone()));

    // A selection, here made backwards, takes every paragraph it touches.
    app.ui.text_edit.as_mut().unwrap().caret = 2;
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, WORD[1], 120).unwrap();
    assert_eq!(shown(&mut app), Some(vec![changed[1]; 2]));
    set(&mut app, dialog, "preview", false).unwrap();
    assert_eq!(shown(&mut app), None, "Preview off");
    set(&mut app, dialog, "preview", true).unwrap();
    assert!(shown(&mut app).is_some());
    // The caret moves on under the open dialog, as a script can do: OK no longer knows its paragraphs.
    app.ui.text_edit.as_mut().unwrap().caret = 8;
    set(&mut app, dialog, WORD[1], 125).unwrap();
    assert_eq!(shown(&mut app), None);
    let refused = crate::dialogs::confirm(&mut app, &ctx, dialog).expect_err("OK is refused, not answered with success");
    assert!(!refused.is_empty());
    assert_eq!((history(&app).0, stored(&app, id)), (before, untouched));
    assert!(app.framework.dialogs.get_dyn(dialog).is_some(), "the refused dialog stays open");
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();

    let dialog = open_dialog(&mut app);
    assert_eq!(word(&app, dialog), [80.0, 100.0, 133.0], "the refused values are gone");
    set(&mut app, dialog, WORD[1], 120).unwrap();
    ok(&mut app, dialog);
    assert_eq!(stored(&app, id), changed);
    crate::type_tool::commit(&mut app);
    assert_eq!(history(&app), (before + 1, "Edit Type Layer".to_owned()));
}

#[test]
fn the_canvas_filter_preview_leaves_the_dialog_to_the_font_preview() {
    let mut app = new_app();
    text(&mut app);
    app.ui.tool = crate::state::Tool::Type;
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, WORD[1], 120).unwrap();
    assert!(crate::canvas::ensure_filter_preview(&mut app, 0, &ctx).is_none());
    assert!(app.filter_preview.is_none(), "no engine preview job for a key that is no command");
}

/// A layer under Lock All refuses `type.setStyle` as a whole: OK says so and the dialog stays open with its values.
#[test]
fn a_locked_layer_refuses_ok_and_keeps_the_dialog_open() {
    let mut app = new_app();
    let id = text(&mut app);
    let untouched = stored(&app, id);
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, WORD[1], 120).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let ctx = app.ctx().clone();
    let refused = crate::dialogs::confirm(&mut app, &ctx, dialog).expect_err("a locked layer refuses OK");
    assert!(refused.contains("locked"), "{refused}");
    assert_eq!(stored(&app, id), untouched);
    assert_eq!(word(&app, dialog)[1], 120.0, "the draft is kept");
    app.run("layer.lockLayers", json!({"all": false})).unwrap();
    ok(&mut app, dialog);
    assert_ne!(stored(&app, id), untouched, "OK works once the layer is unlocked");
}

/// The command policy judges OK as the `type.setStyle` it runs, before the dialog closes.
#[test]
fn control_judges_ok_as_the_type_set_style_it_runs() {
    use crate::control::{ControlRequest, Reply, handle};
    let services =
        crate::Services {
            automation_command: Some(Box::new(|id, _| {
                if id == "type.setStyle" { Err(photocraft_engine::EngineError::Other("formatting denied".into())) } else { Ok(()) }
            })),
            ..Default::default()
        };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let layer = text(&mut app);
    let untouched = stored(&app, layer);
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, WORD[1], 120).unwrap();
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": dialog.value().to_string()}));
    let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!((reply["ok"].clone(), reply["error"].clone()), (json!(false), json!("formatting denied")), "{reply}");
    assert!(app.framework.dialogs.get_dyn(dialog).is_some(), "the dialog stays open");
    assert_eq!(stored(&app, layer), untouched);
}

/// The engine's own authorizer is asked before the dialog closes: the reply carries its refusal and the dialog keeps its
/// values.
#[test]
fn control_answers_with_the_engines_refusal_of_type_set_style() {
    use crate::control::{ControlRequest, Reply, handle};
    fn gate(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id == "type.setStyle" { Err(photocraft_engine::EngineError::Other("formatting denied".into())) } else { Ok(()) }
    }
    let services = crate::Services { automation_authorize: Some(gate), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let layer = text(&mut app);
    let untouched = stored(&app, layer);
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, WORD[1], 120).unwrap();
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new("ui.dialog.confirm", json!({"dialog": dialog.value().to_string()}));
    let Reply::Done(reply) = handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(reply["ok"], json!(false), "{reply}");
    assert!(reply["error"].as_str().is_some_and(|e| e.contains("formatting denied")), "{reply}");
    assert_eq!(stored(&app, layer), untouched);
    assert!(app.framework.dialogs.get_dyn(dialog).is_some(), "the dialog stays open");
    assert_eq!(word(&app, dialog)[1], 120.0, "the draft is kept");
}

#[test]
fn without_a_type_layer_it_sets_the_next_types_values() {
    let mut app = new_app();
    let before = history(&app);
    let id = open_dialog(&mut app);
    set(&mut app, id, WORD[1], 120).unwrap();
    set(&mut app, id, AUTO_LEADING, 170).unwrap();
    ok(&mut app, id);
    assert_eq!(history(&app), before, "no history state");

    // A type layer made active under the open dialog is not what it was opened on: OK changes neither.
    let id = open_dialog(&mut app);
    set(&mut app, id, WORD[1], 90).unwrap();
    let layer = text(&mut app);
    let untouched = stored(&app, layer);
    let ctx = app.ctx().clone();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err(), "the refused OK is not answered with success");
    assert_eq!(stored(&app, layer), untouched);
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    app.run("layer.delete", json!({"layer": layer.0})).unwrap();

    let id = open_dialog(&mut app);
    assert_eq!((word(&app, id), fields(&app, id).number(AUTO_LEADING)), ([80.0, 120.0, 133.0], Some(170.0)), "it opens on them again");
    let new = defaults::default_style_params(&app, &app.ui.tool_options);
    assert_eq!((&new["wordSpacing"]["desired"], &new[AUTO_LEADING]), (&json!(120.0), &json!(170.0)));
}

#[test]
fn auto_leading_past_the_dialogs_limit_is_left_out_of_ok() {
    let style = ParagraphStyle { auto_leading: 6.0, ..Default::default() };
    let stored = stored_values(&[style]);
    assert!(!props(&fields_of(&stored), &Value::Object(stored.clone())).contains_key(AUTO_LEADING));
}

/// What the alert `id` says.
fn message_of(app: &PhotocraftApp, id: DialogId) -> String {
    let alert = app.framework.dialogs.get_dyn(id).and_then(|dialog| dialog.downcast_ref::<HostedAlert>()).unwrap();
    alert.json_fields().and_then(|fields| fields.get("message")?.as_str().map(str::to_owned)).unwrap_or_default()
}

/// The app's open dialogs, to be driven with the mouse and keys.
fn drive(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

/// The open dialog on an empty document, driven as [`drive`] does.
fn harness() -> (Harness<'static, Box<PhotocraftApp>>, DialogId) {
    let mut app = new_app();
    let id = open_dialog(&mut app);
    (drive(app), id)
}

/// A scripted click's OK is held to the authorizer and the command hook before the dialog closes.
#[test]
fn an_injected_ok_the_automation_policy_refuses_keeps_the_dialog_and_its_values() {
    fn deny(_: &str, _: &Value) -> photocraft_engine::Result<()> {
        Err(photocraft_engine::EngineError::Other("formatting denied".into()))
    }
    for hook in [false, true] {
        let mut app = new_app();
        let layer = text(&mut app);
        let untouched = stored(&app, layer);
        let dialog = open_dialog(&mut app);
        set(&mut app, dialog, WORD[1], 120).unwrap();
        if hook {
            app.services.automation_command = Some(Box::new(deny));
        } else {
            app.services.automation_authorize = Some(deny);
        }
        let mut h = drive(app);
        h.state_mut().automation_input = true;
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(4);
        assert!(h.state().framework.dialogs.get_dyn(dialog).is_some(), "hook {hook}: the dialog stays open");
        assert_eq!(word(h.state(), dialog)[1], 120.0, "hook {hook}: the draft is kept");
        assert_eq!(stored(h.state(), layer), untouched);
    }
}

#[test]
fn typed_text_is_held_to_the_rows_range_and_enter_keeps_the_dialog_open_after_an_alert() {
    let (mut h, id) = harness();
    let mut enter = |text: &str, key: egui::Key| {
        h.get_by_role_and_label(Role::SpinButton, "Word Spacing: Minimum").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(1);
        h.event(egui::Event::Text(text.to_owned()));
        h.run_steps(1);
        h.key_press(key);
        h.run_steps(4);
        let dialogs = h.state().framework.dialogs.open_dialogs();
        let alerts: Vec<_> = dialogs.iter().filter(|d| d.id != id).map(|d| d.id).collect();
        assert!(dialogs.iter().any(|d| d.id == id), "{text}: the dialog stays open");
        let ctx = h.ctx.clone();
        for alert in &alerts {
            let message = message_of(h.state(), *alert);
            assert!(message.contains("133"), "the limit in force: {message}");
            crate::dialogs::cancel(h.state_mut(), &ctx, *alert).unwrap();
        }
        h.run_steps(4);
        (word(h.state(), id), alerts.len())
    };
    use egui::Key::{Enter, Tab};
    assert_eq!(enter("30+20 px", Tab), ([50.0, 100.0, 133.0], 0), "a sum, without its unit");
    assert_eq!(enter("abc", Tab), ([50.0, 100.0, 133.0], 0), "no number: the last value, silently");
    assert_eq!(enter("-", Tab), ([50.0, 100.0, 133.0], 1), "a lone minus is reported");
    assert_eq!(enter("200", Enter), ([133.0, 133.0, 133.0], 1), "past the row's maximum: the nearest limit and an alert");
}

#[test]
fn escape_undoes_a_label_drag_and_cancel_takes_the_alert_of_its_entry_along() {
    let (mut h, id) = harness();
    let field = h.get_by_role_and_label(Role::SpinButton, "Word Spacing: Minimum").rect();
    let label = field.left_center() - egui::vec2(40.0, 0.0);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.event(egui::Event::PointerMoved(label));
    h.run_steps(2);
    h.event(button(label, true));
    h.run_steps(2);
    for step in 1..=4 {
        h.event(egui::Event::PointerMoved(label + egui::vec2(10.0 * step as f32, 0.0)));
        h.run_steps(1);
    }
    let dragged = word(h.state(), id);
    assert!(dragged[0] > 100.0 && dragged[1] == dragged[0], "Desired follows the drag: {dragged:?}");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.event(button(label + egui::vec2(40.0, 0.0), false));
    h.run_steps(2);
    assert_eq!(word(h.state(), id), [80.0, 100.0, 133.0]);

    h.get_by_role_and_label(Role::SpinButton, "Word Spacing: Minimum").click();
    h.run_steps(2);
    h.event(egui::Event::Text("2000".to_owned()));
    h.run_steps(1);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);
    let open: Vec<_> = h.state().framework.dialogs.open_dialogs().iter().map(|dialog| dialog.key.clone()).collect();
    assert!(open.is_empty(), "{open:?}");
}
