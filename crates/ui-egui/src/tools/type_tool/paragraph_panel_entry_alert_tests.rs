//! BUG-PARAGRAPH-PANEL-FIELD-ENTRY-ALERTS (#31463): a number outside the range of a Paragraph panel field applies the
//! closest limit in one history state and shows one alert; text that is no number shows one alert and changes nothing.
//! The fields shown in another unit than points were not measured and stay silent.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Digits, I18n, Region};
use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The Paragraph panel and the app's dialogs over a selected paragraph text layer with a 12 pt left indent.
fn rig(unit: &str) -> (Fixture, Rc<RefCell<Box<PhotocraftApp>>>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 500, "height": 400, "resolution": 72})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": unit})).unwrap();
    app.sync_views();
    let created = app.run("type.create", json!({"text": "Hello", "size": 18, "x": 40, "y": 40, "box": [400, 300]})).unwrap();
    let id = LayerId(created["layer"].as_u64().unwrap());
    app.run("type.setStyle", json!({"layer": id.0, "startIndent": 12})).unwrap();
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag("en-US"), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-paragraph-entry-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            let mut app = shown.borrow_mut();
            ui.set_width(340.0);
            super::character_panel(&mut app, ui, true);
            crate::dialogs::run(&mut app, ui);
        });
    });
    f.host(Arc::new(host)).room(egui::vec2(420.0, 900.0)).settle();
    (f, app, id)
}

/// The layer's left indent in points and the number of history states.
fn state(app: &RefCell<Box<PhotocraftApp>>, id: LayerId) -> (f32, usize) {
    let app = app.borrow();
    let doc = app.session.active().unwrap();
    let indent = super::super::text_layer(&doc.doc, id).unwrap().paragraph_runs()[0].style.start_indent_pt;
    (indent, doc.history.entries().len())
}

/// The messages of the open alerts, from the list `ui.inspect` reports.
fn alerts(app: &RefCell<Box<PhotocraftApp>>) -> Vec<String> {
    let app = app.borrow();
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message").and_then(Value::as_str).map(str::to_owned)).collect()
}

#[test]
fn a_refused_entry_shows_one_alert_and_a_clamped_one_is_one_history_state() {
    // (type unit, typed, the indent it leaves in points, new history states, the alert's end); 72 ppi, so 1 px is 1 pt
    let cases = [
        ("points", "5000", 1296.0, 1, Some("Closest value inserted.")),
        ("points", "-5000", -1296.0, 1, Some("Closest value inserted.")),
        ("points", "abc", 12.0, 0, Some("Restored last valid value.")),
        ("points", "30", 30.0, 1, None),
        ("pixels", "5000", 1296.0, 1, None),
        ("pixels", "abc", 12.0, 0, None),
    ];
    for (unit, typed, indent, steps, alert) in cases {
        let (mut f, app, id) = rig(unit);
        let (_, before) = state(&app, id);
        let field = f.by_label("Indent left margin").expect("the left indent field");
        f.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        let (after, states) = state(&app, id);
        assert_eq!(after, indent, "{typed} {unit}: the indent");
        assert_eq!(states, before + steps, "{typed} {unit}: history states");
        let shown = alerts(&app);
        assert_eq!(shown.len(), usize::from(alert.is_some()), "{typed} {unit}: {shown:?}");
        let Some(end) = alert else { continue };
        let (low, high) = shown[0].split_once(" and ").expect("a range");
        assert!(low.contains("-1296") && high.contains("1296") && !high.contains("-1296"), "{typed} {unit}: both limits: {shown:?}");
        assert!(shown[0].ends_with(end), "{typed} {unit}: {shown:?}");
        f.key(Key::Enter, Modifiers::NONE).settle();
        assert!(alerts(&app).is_empty(), "{typed} {unit}: Enter closes the alert");
        assert_eq!(state(&app, id), (after, states), "{typed} {unit}: closing it changes nothing");
    }
}
