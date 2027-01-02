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

const COMMA: &str = "de-DE";

/// How a typed entry is ended.
#[derive(Clone, Copy, Debug)]
enum End {
    Tab,
    Enter,
    ClickOk,
}

/// The dialog open over an empty document at 99.5 × 50 px, in `region`.
fn rig(region: &str) -> (Fixture, App, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    let settings = crate::type_tool::TypeSnapshot::live(&app);
    let id = open(&mut app, [10.0, 10.0], 99.5, 50.0, [109.5, 60.0], &settings);
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag(region), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-paragraph-size-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || crate::dialogs::run(&mut shown.borrow_mut(), ui));
    });
    f.host(Arc::new(host)).room(egui::vec2(900.0, 700.0)).settle();
    (f, app, id)
}

/// Types over the text the opening dialog selected in Width, one character a frame as keystrokes come, and ends the
/// entry. No text means a digit typed and deleted again.
fn enter(f: &mut Fixture, typed: &str, end: End) {
    for c in if typed.is_empty() { "7" } else { typed }.chars() {
        f.type_text(&c.to_string()).settle();
    }
    if typed.is_empty() {
        f.key(Key::Backspace, Modifiers::NONE).settle();
    }
    match end {
        End::Tab => f.key(Key::Tab, Modifiers::NONE),
        End::Enter => f.key(Key::Enter, Modifiers::NONE),
        End::ClickOk => {
            let ok = f.by_label("OK").expect("the OK button");
            f.click(&ok)
        }
    };
    f.settle();
}

fn width(app: &App, id: DialogId) -> Option<f64> {
    app.borrow().framework.dialogs.open_dialogs().iter().find(|d| d.id == id)?.fields.as_ref()?["width"].as_f64()
}

fn alerts(app: &App) -> Vec<String> {
    let app = app.borrow();
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// Tab, Enter and OK check the entry: one alert with the range, and the field holds what the reference puts there. Enter
/// and OK leave the dialog open.
#[test]
fn an_entry_the_field_cannot_take_shows_one_alert_and_leaves_the_dialog_open() {
    for (typed, ends, after) in [
        ("-50", RANGE, 0.0),
        ("300001", RANGE, 300_000.0),
        ("", RANGE, 99.5),
        ("abc", INVALID, 99.5),
        ("12abc", INVALID, 99.5),
        ("0.5", INVALID, 99.5),
        ("12.5", INVALID, 99.5),
        ("50%", INVALID, 50.0),
        ("0.5%", INVALID, 99.5),
    ] {
        for end in [End::Tab, End::Enter, End::ClickOk] {
            let (mut f, app, id) = rig(COMMA);
            let history = app.borrow().session.active().unwrap().history.entries().len();
            enter(&mut f, typed, end);
            let shown = alerts(&app);
            assert_eq!(shown.len(), 1, "{typed:?} {end:?}: one alert: {shown:?}");
            assert!(shown[0].ends_with(ends) && shown[0].contains("300"), "{typed:?} {end:?}: {shown:?}");
            assert_eq!(width(&app, id), Some(after), "{typed:?} {end:?}: the dialog is open with this width");
            assert_eq!(app.borrow().session.active().unwrap().history.entries().len(), history, "{typed:?} {end:?}: nothing made");
        }
    }
}

/// The region's own mark is a number: no alert, and Enter is OK.
#[test]
fn the_regions_own_decimal_mark_is_taken() {
    for (region, typed) in [(COMMA, "12,5"), ("en-US", "12.5")] {
        let (mut f, app, id) = rig(region);
        enter(&mut f, typed, End::Tab);
        assert_eq!((width(&app, id), alerts(&app)), (Some(12.5), vec![]), "{region}");
        f.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((width(&app, id), alerts(&app)), (None, vec![]), "{region}: Enter closes the dialog");
        let app = app.borrow();
        let layer = app.ui.text_edit.as_ref().expect("Enter makes the text").layer;
        let layer = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(layer)).unwrap();
        let photocraft_doc::LayerContent::Text(text) = &layer.content else { panic!("a type layer") };
        assert!(matches!(text.shape, photocraft_doc::text::TextShape::Box { width: 12.5, height: 50.0, .. }), "{region}: {:?}", text.shape);
    }
}

/// Automation gets an error that names the field instead of an alert, and the value stays.
#[test]
fn a_value_set_out_of_range_is_refused_by_name() {
    let (_f, app, id) = rig(COMMA);
    let ctx = app.borrow().ctx().clone();
    for value in [json!(-1.0), json!(300_001.0), json!("abc")] {
        let e = app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, HEIGHT, value.clone()).unwrap_err();
        assert!(e.contains(HEIGHT), "{value}: {e}");
    }
    app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, HEIGHT, json!(300_000.0)).unwrap();
}

/// Types `typed` over Width and stays in the field, then confirms the dialog the way `ui.dialog.confirm` does.
fn confirm_open_entry(f: &mut Fixture, app: &App, id: DialogId, typed: &str) -> Result<(), String> {
    for c in typed.chars() {
        f.type_text(&c.to_string()).settle();
    }
    let ctx = app.borrow().ctx().clone();
    let confirmed = crate::dialogs::confirm(&mut app.borrow_mut(), &ctx, id);
    f.settle();
    confirmed
}

/// An entry that is no number and still open is refused at confirm, by the field's name: the dialog stays open and
/// nothing is made. The same dialog confirms once the entry is a number.
#[test]
fn confirm_refuses_an_open_entry_that_is_not_a_number() {
    for typed in ["abc", "a", "a1", "0.5", "12.5", "0.5%"] {
        let (mut f, app, id) = rig(COMMA);
        let history = app.borrow().session.active().unwrap().history.entries().len();
        let error = confirm_open_entry(&mut f, &app, id, typed).unwrap_err();
        assert!(error.contains("Width"), "{typed:?}: {error}");
        assert!(width(&app, id).is_some(), "{typed:?}: the dialog is open");
        assert_eq!(app.borrow().session.active().unwrap().history.entries().len(), history, "{typed:?}: nothing made");
    }
    // A field already at the low end proposes no new value for text that is no number, and is refused all the same.
    let (mut f, app, id) = rig(COMMA);
    let ctx = app.borrow().ctx().clone();
    app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, WIDTH, json!(0.0)).unwrap();
    f.settle();
    let error = confirm_open_entry(&mut f, &app, id, "abc").unwrap_err();
    assert!(error.contains("Width") && width(&app, id).is_some(), "{error}");
    let (mut f, app, id) = rig(COMMA);
    confirm_open_entry(&mut f, &app, id, "abc").unwrap_err();
    f.key(Key::A, Modifiers::COMMAND).settle();
    f.type_text("7").settle();
    let ctx = app.borrow().ctx().clone();
    crate::dialogs::confirm(&mut app.borrow_mut(), &ctx, id).expect("a corrected entry confirms");
    f.settle();
    assert_eq!(width(&app, id), None, "the dialog closed");
}

/// A value set through `ui.dialog.set` replaces the open entry, so the dialog confirms with it.
#[test]
fn a_value_set_over_an_open_entry_that_is_not_a_number_lifts_the_refusal() {
    let (mut f, app, id) = rig(COMMA);
    confirm_open_entry(&mut f, &app, id, "abc").unwrap_err();
    let ctx = app.borrow().ctx().clone();
    app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, WIDTH, json!(40.0)).unwrap();
    f.settle();
    crate::dialogs::confirm(&mut app.borrow_mut(), &ctx, id).expect("the set value confirms");
}

/// A set to the size the field already holds leaves its open text in place, so the refusal stays until the entry ends.
#[test]
fn a_set_to_the_size_the_field_holds_keeps_the_refusal_over_its_open_entry() {
    let (mut f, app, id) = rig(COMMA);
    confirm_open_entry(&mut f, &app, id, "abc").unwrap_err();
    let ctx = app.borrow().ctx().clone();
    let held = width(&app, id).expect("the dialog is open");
    app.borrow_mut().framework.dialogs.set_json_field(&ctx, id, WIDTH, json!(held)).unwrap();
    f.settle();
    let error = crate::dialogs::confirm(&mut app.borrow_mut(), &ctx, id).unwrap_err();
    assert!(error.contains("Width") && width(&app, id).is_some(), "{error}");
    f.key(Key::Tab, Modifiers::NONE).settle();
    assert!(width(&app, id).is_some(), "leaving the field shows the alert and keeps the dialog");
}

/// The region's own mark is a number, so an open entry with it confirms; a point is no mark of a decimal-comma region.
#[test]
fn confirm_takes_an_open_entry_with_the_regions_own_mark() {
    for (region, typed) in [(COMMA, "12,5"), ("en-US", "12.5")] {
        let (mut f, app, id) = rig(region);
        confirm_open_entry(&mut f, &app, id, typed).unwrap_or_else(|error| panic!("{region} {typed:?}: {error}"));
        assert_eq!(width(&app, id), None, "{region} {typed:?}: the dialog closed");
    }
}
