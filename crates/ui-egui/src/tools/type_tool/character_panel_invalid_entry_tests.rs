//! BUG-CHARACTER-PANEL-INVALID-ENTRY-ALERT (#17865): under a decimal-comma region, text in the Character panel's size
//! field that is not a valid number ("abc", "0.004", "12.345") shows the invalid-entry alert once and the layer keeps
//! its size with no history state added; "12,5" and typed units still set the size. A decimal-point region keeps
//! today's reading. Each fixture sets its own region, so the machine's locale does not matter.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Digits, I18n, Region};
use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

type App = Rc<RefCell<Box<PhotocraftApp>>>;

const DOT: &str = "en-US";
const COMMA: &str = "de-DE";
const INVALID: &str = "Invalid numeric entry. A number between";
const RESTORED: &str = "Restored last valid value.";

/// The Character panel and the app's dialogs over one selected 30 pt type layer at 72 ppi, in `locale`.
fn rig(locale: &str) -> (Fixture, App, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let id = LayerId(app.run("type.create", json!({"text": "Hello", "size": 30, "x": 40, "y": 100})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag(locale), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-character-invalid-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            let mut app = shown.borrow_mut();
            ui.set_width(340.0);
            super::character_panel(&mut app, ui, false);
            crate::dialogs::run(&mut app, ui);
        });
    });
    f.host(Arc::new(host)).room(egui::vec2(420.0, 1100.0)).settle();
    (f, app, id)
}

/// Selects the size field's text, types `pieces` one frame each, as keystrokes come, and commits with Enter.
fn enter(f: &mut Fixture, pieces: &[&str]) {
    let target = f.by_label("Font size").expect("the Font size field");
    f.click(&target).key(Key::A, Modifiers::COMMAND);
    for piece in pieces {
        f.type_text(piece).settle();
    }
    f.key(Key::Enter, Modifiers::NONE).settle();
}

fn size(app: &App, id: LayerId) -> f32 {
    super::super::text_layer(&app.borrow().session.active().unwrap().doc, id).unwrap().char_runs()[0].style.size_pt
}

fn history(app: &App) -> usize {
    app.borrow().session.active().unwrap().history.entries().len()
}

fn alerts(app: &App) -> Vec<String> {
    let app = app.borrow();
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn text_that_is_not_a_number_under_a_decimal_comma_keeps_the_size_with_the_invalid_entry_alert() {
    for typed in [&["abc"][..], &["0.004"], &["12.345"], &["1", "2", ".", "3", "4", "5"]] {
        let (mut f, app, id) = rig(COMMA);
        let steps = history(&app);
        enter(&mut f, typed);
        assert_eq!(size(&app, id), 30.0, "{typed:?}: the size stays");
        assert_eq!(history(&app), steps, "{typed:?}: no history state");
        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "{typed:?}: one alert: {shown:?}");
        assert!(shown[0].starts_with(INVALID) && shown[0].ends_with(RESTORED), "{typed:?}: the invalid-entry alert: {shown:?}");
        assert!(shown[0].contains("0,01"), "{typed:?}: the alert names the range with the region's decimal mark: {shown:?}");
        let open = crate::dialogs::alerts::alerts(&app.borrow());
        crate::dialogs::testing::confirm(&mut app.borrow_mut(), open[0]).unwrap();
        f.settle();
        assert!(alerts(&app).is_empty(), "{typed:?}: OK closes the alert");
        assert_eq!(size(&app, id), 30.0, "{typed:?}: OK keeps the size");
    }
}

#[test]
fn a_comma_decimal_and_typed_units_still_set_the_size_under_a_decimal_comma() {
    for (typed, points) in [("12,5", 12.5), ("10px", 10.0), ("1in", 72.0), ("1cm", 72.0 / 2.54)] {
        let (mut f, app, id) = rig(COMMA);
        enter(&mut f, &[typed]);
        assert!((f64::from(size(&app, id)) - points).abs() < 0.01, "{typed}: {points} pt, got {}", size(&app, id));
        assert!(alerts(&app).is_empty(), "{typed}: no alert: {:?}", alerts(&app));
    }
}

#[test]
fn a_decimal_point_region_keeps_today_s_reading() {
    let (mut f, app, id) = rig(DOT);
    enter(&mut f, &["12.5"]);
    assert_eq!(size(&app, id), 12.5, "12.5 sets 12.5 pt");
    assert!(alerts(&app).is_empty(), "no alert: {:?}", alerts(&app));
}
