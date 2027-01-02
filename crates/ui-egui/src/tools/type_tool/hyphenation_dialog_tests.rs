//! The Hyphenation dialog (#29152) through its panel menu row and its control-channel fields.

use craft::ui::menu::PanelRow;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::*;
use crate::new_layer_ui::testing::{fields, top};
use crate::tools::type_tool::text_layer;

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
    let rows = (entry.rows)(app);
    let hyphenation = CommandRef::from(ParagraphMenuCommand::Hyphenation);
    let command = rows.iter().find_map(|row| match row {
        PanelRow::Command(command) if *command == hyphenation => Some(command),
        _ => None,
    });
    let command = command.expect("the Hyphenation... row");
    let ctx = app.ctx().clone();
    assert_eq!((entry.run)(app, &ctx, command), crate::panels::registry::PanelRun::Handled);
    top(app)
}

/// Sets `field` through the control surface.
fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    crate::new_layer_ui::testing::set(app, id, field, value)?;
    crate::dialogs::take_results(app, &ctx);
    Ok(())
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// What `get` says of each paragraph.
fn each<T>(app: &PhotocraftApp, id: LayerId, get: impl Fn(&ParagraphStyle) -> T) -> Vec<T> {
    let t = text_layer(&app.session.active().unwrap().doc, id).unwrap();
    let runs = t.paragraph_runs();
    photocraft_text::layout::split_paragraphs(&t.text)
        .into_iter()
        .map(|p| {
            let mut end = 0;
            let run = runs.iter().find(|r| {
                end += r.len;
                p.start < end
            });
            get(&run.unwrap().style)
        })
        .collect()
}

/// Each paragraph's hyphenation switch, word length and zone.
fn stored(app: &PhotocraftApp, id: LayerId) -> Vec<(bool, f64, f64)> {
    each(app, id, |p| (p.hyphenate, (LIMITS[0].get)(p), (LIMITS[4].get)(p)))
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn ok_sets_every_paragraph_of_the_selected_layers_in_one_step_and_leaves_mixed_values() {
    let mut app = new_app();
    let layers = [text(&mut app), text(&mut app)];
    app.run("type.setStyle", json!({"layer": layers[0].0, "range": [0, 1], "hyphenateWordSize": 9})).unwrap();
    app.run("layer.select", json!({"layer": layers[0].0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": layers[1].0, "mode": "add"})).unwrap();
    let (before, words) = (steps(&app), stored(&app, layers[0]).iter().map(|s| s.1).collect::<Vec<_>>());

    let id = open_dialog(&mut app);
    assert!(fields(&app, id).is_mixed("hyphenateWordSize"));
    set(&mut app, id, "hyphenate", json!(true)).unwrap();
    set(&mut app, id, "hyphenationZone", json!(5)).unwrap();
    ok(&mut app, id);

    assert_eq!(steps(&app), before + 1);
    for layer in layers {
        assert!(stored(&app, layer).iter().all(|&(on, _, zone)| on && zone == 60.0), "5 picas are 60 points: {:?}", stored(&app, layer));
    }
    assert_eq!(stored(&app, layers[0]).iter().map(|s| s.1).collect::<Vec<_>>(), words, "the mixed word length stays per paragraph");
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
    let (before, untouched) = (steps(&app), stored(&app, id));

    let shown = |app: &mut PhotocraftApp| crate::type_font_preview::display_doc(app, 0).map(|(doc, _)| (*text_layer(&doc, id).unwrap()).clone());
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, "hyphenate", json!(true)).unwrap();
    let preview = shown(&mut app).expect("the canvas previews the dialog");
    assert!(preview.paragraph_runs().last().unwrap().style.hyphenate);
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert!(shown(&mut app).is_none(), "Cancel ends the preview");
    assert_eq!((steps(&app), stored(&app, id)), (before, untouched));
    assert!(app.ui.text_edit.is_some(), "the edit goes on");

    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, "hyphenate", json!(true)).unwrap();
    ok(&mut app, dialog);
    assert_eq!(stored(&app, id).iter().map(|s| s.0).collect::<Vec<_>>(), [false, true]);
    assert!(app.ui.text_edit.is_some());
    crate::type_tool::commit(&mut app);
    let entries = app.session.active().unwrap().history.entries();
    assert_eq!((steps(&app), entries.last().map(String::as_str)), (before + 1, Some("Edit Type Layer")));
}

#[test]
fn without_a_type_layer_it_sets_the_next_types_values() {
    let mut app = new_app();
    let before = steps(&app);
    let id = open_dialog(&mut app);
    set(&mut app, id, "hyphenate", json!(true)).unwrap();
    set(&mut app, id, "hyphenateWordSize", json!(8)).unwrap();
    ok(&mut app, id);
    assert_eq!(steps(&app), before, "no history state");

    let id = open_dialog(&mut app);
    assert_eq!(fields(&app, id).number("hyphenateWordSize"), Some(8.0), "it opens on them again");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    let new = defaults::default_style_params(&app, &app.ui.tool_options);
    assert_eq!((&new["hyphenate"], &new["hyphenateWordSize"]), (&Value::from(true), &json!(9.0)), "a word needs more letters than the stored length");
}

#[test]
fn values_the_fields_show_differently_are_mixed_and_stay_as_stored_unless_edited() {
    let mut app = new_app();
    let id = text(&mut app);
    // No limit (0) and a limit of 2 show alike; a zone of 40 points is not a whole number of picas.
    app.run("type.setStyle", json!({"layer": id.0, "hyphenationZone": 40})).unwrap();
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 1], "hyphenateLimit": 2})).unwrap();
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let limits = |app: &PhotocraftApp| each(app, id, |p| (p.hyphenate_limit, p.hyphenation_zone));
    assert_eq!(limits(&app), [(2, 40.0), (0, 40.0)]);

    let dialog = open_dialog(&mut app);
    assert!(fields(&app, dialog).is_mixed("hyphenateLimit"), "stored 0 and 2 are not one value");
    set(&mut app, dialog, "hyphenate", json!(true)).unwrap();
    ok(&mut app, dialog);
    assert_eq!(limits(&app), [(2, 40.0), (0, 40.0)], "what was not edited stays as stored");

    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, "hyphenationZone", json!(4)).unwrap();
    ok(&mut app, dialog);
    assert_eq!(limits(&app), [(2, 48.0), (0, 48.0)], "an edited value is stored");
}

// The controls as they are drawn: each has an accessible name that starts with its label and a tooltip, the arrow keys
// step a number (Shift by more), and a drag on a number's label scrubs it and stops at its limits.

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog open on a type layer that hyphenates, so its rows are not greyed.
fn shown() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let made = app.run("type.create", json!({"text": "First\nSecond", "x": 40, "y": 80})).unwrap();
    app.run("type.setStyle", json!({"layer": made["layer"].as_u64().unwrap(), "hyphenate": true})).unwrap();
    let id = open(&mut app).unwrap();
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let mut h = h;
    h.run_steps(4);
    (h, id)
}

fn number(h: &H, id: DialogId, key: &str) -> f64 {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|form| form.fields().number(key)).expect("the field has a number")
}

fn named<'a>(h: &'a H, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.starts_with(label)))
        .unwrap_or_else(|| panic!("{role:?} {label}"))
}

fn tips_at(h: &mut H, at: Pos2) -> Vec<String> {
    h.hover_at(at);
    h.run_steps(45);
    h.query_all_by_role(Role::Tooltip).filter_map(|node| node.accesskit_node().label()).collect()
}

fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * (step as f32 / 6.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

#[test]
fn every_control_has_an_accessible_name_and_a_tooltip() {
    let (mut h, _) = shown();
    let mut want: Vec<(Role, String, String)> = LIMITS.iter().map(|l| (Role::SpinButton, (l.label)().to_string(), (l.tip)().to_string())).collect();
    want.extend([
        (Role::CheckBox, "Hyphenation".into(), "Let long words break at the end of a line".into()),
        (Role::CheckBox, "Hyphenate Capitalized Words".into(), "Also split words that start with a capital letter".into()),
    ]);
    for (role, label, tip) in want {
        let at = named(&h, role, label.trim_end_matches(':')).rect().center();
        let tips = tips_at(&mut h, at);
        assert!(tips.contains(&tip), "{label}: {tips:?}");
    }
}

#[test]
fn the_greyed_preview_box_explains_itself() {
    let (mut h, _) = shown();
    let at = named(&h, Role::CheckBox, "Preview").rect().center();
    let tips = tips_at(&mut h, at);
    assert!(tips.iter().any(|t| t == "Available while text is edited"), "{tips:?}");
}

#[test]
fn the_arrow_keys_step_a_number_and_shift_steps_it_by_more() {
    let (mut h, id) = shown();
    named(&h, Role::SpinButton, "After First").click();
    h.run_steps(2);
    let start = number(&h, id, "hyphenateAfterFirst");
    h.key_press(Key::ArrowUp);
    h.run_steps(3);
    let up = number(&h, id, "hyphenateAfterFirst");
    assert_eq!(up, start + 1.0);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert_eq!(number(&h, id, "hyphenateAfterFirst"), start);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.run_steps(3);
    let big = number(&h, id, "hyphenateAfterFirst");
    assert!(big > up && big <= 15.0, "Shift steps further than one: {big}");
}

#[test]
fn dragging_a_label_scrubs_its_number_by_whole_steps_and_stops_at_the_limits() {
    let (mut h, id) = shown();
    let label = named(&h, Role::Label, "Words Longer Than").rect().center();
    let start = number(&h, id, "hyphenateWordSize");
    drag(&mut h, label, label + egui::vec2(30.0, 0.0));
    let up = number(&h, id, "hyphenateWordSize");
    assert!(up > start && up.fract() == 0.0, "a drag right raises it by whole steps: {start} to {up}");
    drag(&mut h, label, label + egui::vec2(900.0, 0.0));
    assert_eq!(number(&h, id, "hyphenateWordSize"), 25.0, "it stops at the upper limit");
    drag(&mut h, label, label - egui::vec2(900.0, 0.0));
    assert_eq!(number(&h, id, "hyphenateWordSize"), 2.0, "it stops at the lower limit");
}
