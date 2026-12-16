//! #17865: the Character panel's size field under a region's number format. Under a decimal comma, text that is no
//! number ("abc") or a number written with a dot ("0.004", "12.345") shows the invalid-entry alert, with the range
//! written with the comma, and the layer keeps its size with no history state. The comma and typed units still set the
//! size, and under a decimal point "12.5" keeps its reading.
//!
//! Each case hosts the panel with its own number format, so the machine's region and other tests do not matter.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Format, I18n};
use craft::ui::testing::Fixture;
use egui::{Key, Modifiers, vec2};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

/// The layer's size before each entry, points.
const START: f32 = 30.0;

/// What one entry into the size field left behind.
struct Entered {
    /// The size of each of the layer's runs.
    sizes: Vec<f32>,
    /// History entries added by the entry.
    new_steps: usize,
    /// The messages of the open alerts.
    alerts: Vec<String>,
}

/// One selected type layer at [`START`] in a 72 ppi document.
fn one_layer() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.resolution_dpi, 72.0);
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let made = app.run("type.create", json!({"text": "Size", "font": "Inter", "size": START, "x": 40, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

fn sizes(app: &PhotocraftApp, id: LayerId) -> Vec<f32> {
    let text = super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    text.char_runs().into_iter().map(|run| run.style.size_pt).collect()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The messages of the alerts open on the app's dialog host, as `ui.inspect` lists them.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    let dialogs = app.framework.dialogs.open_dialogs();
    dialogs.iter().filter(|d| d.key.as_deref() == Some("alert")).filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// Types `text` over the Character panel's size and presses Enter, under the number format of `locale`.
fn entered(locale: &str, text: &str) -> Entered {
    // Wait for the font scan: while it runs the panels repaint every 100 ms.
    let _ = photocraft_text::shared();
    let (app, id) = one_layer();
    let before = history(&app);
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(340.0);
        super::character_panel(&mut shown.borrow_mut(), ui, false);
    });
    let (i18n, _) = I18n::from_owned([], &["en"]);
    i18n.set_format(Format::from_tag(locale));
    let host = Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    fixture.host(Arc::new(host)).room(vec2(420.0, 1200.0)).settle();
    let field = fixture.by_label("Font size").expect("the Character panel's size field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    let app = app.borrow();
    Entered { sizes: sizes(&app, id), new_steps: history(&app) - before, alerts: alerts(&app) }
}

#[test]
fn text_that_is_no_number_under_a_decimal_comma_shows_the_alert_and_keeps_the_size() {
    for text in ["abc", "0.004", "12.345"] {
        let entered = entered("de-DE", text);
        assert!(!entered.sizes.is_empty() && entered.sizes.iter().all(|size| *size == START), "{text}: the layer keeps its size: {:?}", entered.sizes);
        assert_eq!(entered.new_steps, 0, "{text}: no history state");
        let [message] = entered.alerts.as_slice() else { panic!("{text}: one invalid-entry alert: {:?}", entered.alerts) };
        assert!(message.starts_with("Invalid numeric entry."), "{text}: {message}");
        assert!(message.contains("0,1") && !message.contains("0.1"), "{text}: the range is written with the region's decimal comma: {message}");
    }
}

#[test]
fn a_comma_decimal_and_typed_units_still_set_the_size_under_a_decimal_comma() {
    // 1 in is 72 pt and 1 cm 72 / 2.54 pt, at the document's 72 ppi.
    for (text, points) in [("12,5", 12.5), ("10px", 10.0), ("1in", 72.0), ("1cm", 72.0 / 2.54)] {
        let entered = entered("de-DE", text);
        assert!(
            !entered.sizes.is_empty() && entered.sizes.iter().all(|size| (f64::from(*size) - points).abs() < 0.01),
            "{text} sets {points} pt: {:?}",
            entered.sizes
        );
        assert!(entered.alerts.is_empty(), "{text} is a valid size: {:?}", entered.alerts);
    }
}

#[test]
fn twelve_point_five_keeps_its_reading_under_a_decimal_point() {
    let entered = entered("en-US", "12.5");
    assert!(!entered.sizes.is_empty() && entered.sizes.iter().all(|size| *size == 12.5), "12.5 sets 12.5 pt: {:?}", entered.sizes);
    assert!(entered.alerts.is_empty(), "12.5 is a valid size under a decimal point: {:?}", entered.alerts);
}
