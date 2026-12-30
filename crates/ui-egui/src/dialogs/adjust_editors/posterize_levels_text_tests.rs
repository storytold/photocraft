//! #25895: the Posterize dialog's Levels field, as measured in the reference application with a decimal comma: letters
//! are not typed in, text the field cannot read (a lone "-", "4.6") shows the field invalid and commits as the lowest
//! level, 2, whatever the field held, and numbers keep clamping and rounding silently. The Posterize layer's Levels
//! field in Properties keeps its own rules (#25887).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Digits, I18n, Region};
use craft::ui::contract::Role;
use craft::ui::testing::{Fixture, Target};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use crate::{PhotocraftApp, Services};

type App = Rc<RefCell<Option<Box<PhotocraftApp>>>>;

const COMMAND: &str = "image.adjustments.posterize";

/// The Posterize dialog over a new document, in a fixture whose numbers follow `locale` (the fixture owns its format;
/// changing a process-wide catalog would race other tests).
fn dialog(locale: &str) -> (Fixture, App) {
    let slot: App = Rc::default();
    let shown = Rc::clone(&slot);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag(locale), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-posterize-levels-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        if let Some(app) = shown.borrow_mut().as_mut() {
            crate::i18n::with_language(crate::i18n::Lang::EN, || crate::dialogs::run(app, ui));
        }
    });
    f.host(Arc::new(host)).room(egui::vec2(1200.0, 900.0)).settle();
    let mut app = PhotocraftApp::with_context(f.ctx().clone(), photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    crate::adjust_dialog::open(&mut app, COMMAND).expect("the Posterize dialog opens");
    *slot.borrow_mut() = Some(app);
    f.settle();
    (f, slot)
}

fn levels_field(f: &Fixture) -> Target {
    f.by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|n| f.tree().name_of(n.node).is_some_and(|name| name.trim_end_matches(':') == "Levels"))
        .expect("the Levels field")
}

/// Selects the Levels field's text and types `text` over it, leaving the entry open.
fn type_over(f: &mut Fixture, text: &str) {
    let field = levels_field(f);
    f.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).settle();
}

/// The Levels the dialog holds, while it is open.
fn levels(app: &App) -> Option<f64> {
    app.borrow().as_ref().and_then(|app| crate::adjust_dialog::open_params(app)).and_then(|params| params["levels"].as_f64())
}

/// Whether any field in the fixture is marked invalid.
fn shows_invalid(f: &Fixture) -> bool {
    f.tree().update().nodes.iter().any(|(_, node)| node.invalid().is_some())
}

/// Types `text` over the field and lets Tab end the entry; the Levels the dialog then holds.
fn tabbed(f: &mut Fixture, app: &App, text: &str) -> Option<f64> {
    type_over(f, text);
    f.key(Key::Tab, Modifiers::NONE).settle();
    levels(app)
}

/// The Levels the field starts from: a value typed and committed by Tab.
fn from(f: &mut Fixture, app: &App, start: f64) {
    assert_eq!(tabbed(f, app, &start.to_string()), Some(start), "the field starts from {start}");
}

#[test]
fn letters_typed_into_the_levels_field_are_not_inserted() {
    let (mut f, app) = dialog("de-DE");
    type_over(&mut f, "a7");
    let field = levels_field(&f).node;
    assert_eq!(f.tree().focused_key(), field);
    assert_eq!(f.tree().value_of(field), Some("7"));
    f.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(levels(&app), Some(7.0));
}

#[test]
fn a_lone_minus_shows_the_field_invalid_and_commits_as_the_lowest_level() {
    let (mut f, app) = dialog("de-DE");
    from(&mut f, &app, 9.0);
    assert!(!shows_invalid(&f), "a number is a valid entry");
    type_over(&mut f, "-");
    assert!(shows_invalid(&f), "a lone minus shows the field invalid while it is typed");
    f.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(levels(&app), Some(2.0), "a lone minus commits as 2 on Tab, not the previous 9");

    // Enter ends the entry the same way; the dialog may then close with it, so read what it applied.
    let (mut f, app) = dialog("de-DE");
    from(&mut f, &app, 9.0);
    type_over(&mut f, "-");
    f.key(Key::Enter, Modifiers::NONE).settle();
    let applied = levels(&app).or_else(|| {
        let app = app.borrow();
        let (command, params) = app.as_ref()?.session.journal.last()?.clone();
        command.ends_with("posterize").then(|| params["levels"].as_f64()).flatten()
    });
    assert_eq!(applied, Some(2.0), "a lone minus commits as 2 on Enter, not the previous 9");
}

#[test]
fn a_decimal_with_the_mark_the_locale_does_not_use_commits_as_the_lowest_level() {
    let (mut f, app) = dialog("de-DE");
    from(&mut f, &app, 9.0);
    type_over(&mut f, "4.6");
    assert!(shows_invalid(&f), "\"4.6\" where the mark is a comma shows the field invalid while it is typed");
    f.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(levels(&app), Some(2.0), "\"4.6\" commits as 2, not the previous 9");
}

#[test]
fn numbers_keep_clamping_and_rounding() {
    let (mut f, app) = dialog("de-DE");
    for (typed, expected) in [("1", 2.0), ("0", 2.0), ("-5", 2.0), ("300", 255.0), ("4,4", 4.0), ("4,5", 5.0), ("4,6", 5.0)] {
        from(&mut f, &app, 9.0);
        assert_eq!(tabbed(&mut f, &app, typed), Some(expected), "{typed:?}");
    }
}

/// The Posterize layer's Levels in Properties keeps the value over text it cannot read (#25887), where the dialog
/// would commit 2.
#[test]
fn the_properties_levels_field_keeps_its_value_over_text_it_cannot_read() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
    session.execute("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    let mut app = PhotocraftApp::new(session, Services::default());
    app.ui.properties_layer = Some(id.0);
    let body = crate::panels::registry::entry("properties").unwrap().body;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(560.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            app.frame += 1;
            crate::i18n::with_language(crate::i18n::Lang::EN, || body(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let levels = |h: &Harness<'_, Box<PhotocraftApp>>| match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Adjustment(Adjustment::Posterize { levels }) => *levels,
        other => panic!("not a Posterize layer: {other:?}"),
    };
    let before = levels(&h);
    let field = h
        .query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Levels"))
        .expect("the Levels field in Properties");
    field.click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("-".to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
    assert_eq!(levels(&h), before, "a lone minus keeps the layer's Levels in Properties");
}
