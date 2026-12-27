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
    let id = open(&mut app, [10.0, 10.0], 99.5, 50.0, &settings);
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
