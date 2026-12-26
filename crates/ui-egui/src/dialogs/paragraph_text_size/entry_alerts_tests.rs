//! #29450: Width and Height take 0 to 300000 px and say so in an alert. The rules are measured under a decimal comma, so
//! the fixture sets that region itself and the machine's locale does not matter.

use std::cell::RefCell;
use std::rc::Rc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Digits, I18n, Region};
use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};

use super::*;
use crate::state::Tool;

type App = Rc<RefCell<Box<PhotocraftApp>>>;

const RANGE: &str = "Closest value inserted.";
const INVALID: &str = "Restored last valid value.";

/// The dialog open over an empty document at 99.5 × 50 px, in a decimal-comma region.
fn rig() -> (Fixture, App, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    let settings = crate::type_tool::TypeSnapshot::live(&app);
    let id = open(&mut app, [10.0, 10.0], 99.5, 50.0, &settings);
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag("de-DE"), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-paragraph-size-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || crate::dialogs::run(&mut shown.borrow_mut(), ui));
    });
    f.host(Arc::new(host)).room(egui::vec2(900.0, 700.0)).settle();
    (f, app, id)
}

/// Replaces the Width field's text with `typed`, one character a frame as keystrokes come, and presses `end`.
fn enter(f: &mut Fixture, typed: &str, end: Key) {
    let width = f.by_label("Width").expect("the Width field");
    f.click(&width).key(Key::A, Modifiers::COMMAND);
    if typed.is_empty() {
        f.key(Key::Backspace, Modifiers::NONE).settle();
    }
    for c in typed.chars() {
        f.type_text(&c.to_string()).settle();
    }
    f.key(end, Modifiers::NONE).settle();
}

fn width(app: &App, id: DialogId) -> Option<f64> {
    app.borrow().framework.dialogs.open_dialogs().iter().find(|d| d.id == id)?.fields.as_ref()?["width"].as_f64()
}

fn alerts(app: &App) -> Vec<String> {
    let app = app.borrow();
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// Tab and Enter both check the entry: one alert with the range, and the field holds what the reference puts there. The
/// Enter does not also press OK.
#[test]
fn an_entry_the_field_cannot_take_shows_one_alert_and_leaves_the_dialog_open() {
    for (typed, ends, after) in [
        ("-50", RANGE, 0.0),
        ("300001", RANGE, 300_000.0),
        ("", RANGE, 99.5),
        ("abc", INVALID, 99.5),
        ("0.5", INVALID, 99.5),
        ("12.5", INVALID, 99.5),
        ("50%", INVALID, 50.0),
    ] {
        for end in [Key::Tab, Key::Enter] {
            let (mut f, app, id) = rig();
            let layers = app.borrow().session.active().unwrap().doc.layers.len();
            enter(&mut f, typed, end);
            let shown = alerts(&app);
            assert_eq!(shown.len(), 1, "{typed:?} {end:?}: one alert: {shown:?}");
            assert!(shown[0].ends_with(ends) && shown[0].contains("300"), "{typed:?} {end:?}: {shown:?}");
            assert_eq!(width(&app, id), Some(after), "{typed:?} {end:?}: the dialog is open with this width");
            assert_eq!(app.borrow().session.active().unwrap().doc.layers.len(), layers, "{typed:?} {end:?}: no layer");
        }
    }
}

/// The region's own mark is a number: no alert, and Enter is OK.
#[test]
fn a_decimal_comma_is_taken() {
    let (mut f, app, id) = rig();
    enter(&mut f, "12,5", Key::Tab);
    assert_eq!((width(&app, id), alerts(&app)), (Some(12.5), vec![]));
    enter(&mut f, "30,5", Key::Enter);
    assert_eq!((width(&app, id), alerts(&app)), (None, vec![]), "Enter closes the dialog");
    assert!(app.borrow().ui.text_edit.is_some(), "and makes the text");
}

/// Automation gets an error that names the field instead of an alert, and the value stays.
#[test]
fn a_value_set_out_of_range_is_refused_by_name() {
    let (_f, app, id) = rig();
    let ctx = app.borrow().ctx().clone();
    for value in [json!(-1.0), json!(300_001.0), json!("abc")] {
        let e = app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, HEIGHT, value.clone()).unwrap_err();
        assert!(e.contains(HEIGHT), "{value}: {e}");
    }
    app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, HEIGHT, json!(300_000.0)).unwrap();
}
