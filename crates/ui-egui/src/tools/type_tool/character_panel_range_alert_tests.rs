//! BUG-CHARACTER-PANEL-FIELD-RANGE-ALERTS (#17864): a value typed into the Character panel's size, leading, tracking,
//! scale or baseline shift field outside its range shows the closest-value alert once and the closest limit is applied
//! to the selected type layer in one history state. Size and leading go down to 0.01 pt while shown in points; px and
//! mm keep today's 0.1 pt. Each fixture sets its own region, so the machine's locale does not matter.
//!
//! The expected values are what `type.setStyle` stores for the measured limits on a twin layer, not the panel's own
//! constants.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{AppInfo, Host};
use craft::i18n::{Digits, I18n, Region};
use craft::ui::testing::Fixture;
use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use photocraft_doc::text::CharStyle;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type App = Rc<RefCell<Box<PhotocraftApp>>>;

const DOT: &str = "en-US";
const COMMA: &str = "de-DE";
const CLOSEST: &str = "Closest value inserted.";

/// A document with one selected type layer at 30 pt with a fixed 36 pt leading, the type unit `unit`.
fn document(unit: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": unit})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let id = LayerId(app.run("type.create", json!({"text": "Hello", "size": 30, "x": 40, "y": 100})).unwrap()["layer"].as_u64().unwrap());
    app.run("type.setStyle", json!({"layer": id.0, "leading": 36})).unwrap();
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

/// The Character panel and the app's dialogs over `document(unit)`, in `locale`.
fn rig(locale: &str, unit: &str) -> (Fixture, App, LayerId) {
    let (app, id) = document(unit);
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag(locale), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-character-range-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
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

/// Selects the text of the field named `field`, types `text` and commits it with Enter.
fn enter(f: &mut Fixture, field: &str, text: &str) {
    let target = f.by_label(field).unwrap_or_else(|| panic!("the {field} field"));
    f.click(&target).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
}

fn style(app: &PhotocraftApp, id: LayerId) -> CharStyle {
    super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap().char_runs()[0].style.clone()
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The open alerts' messages.
fn alerts(app: &App) -> Vec<String> {
    let app = app.borrow();
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// What `type.setStyle` with `props` stores on a twin layer: the measured limit, through the command.
fn twin(unit: &str, props: Value) -> CharStyle {
    let (mut app, id) = document(unit);
    let mut params = props;
    params["layer"] = json!(id.0);
    app.run("type.setStyle", params).unwrap();
    style(&app, id)
}

/// (field, typed, the measured limit as `type.setStyle` props)
fn cases() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        ("Font size", "2000", json!({"size": 1296})),
        ("Font size", "0", json!({"size": 0.01})),
        ("Font size", "-5", json!({"size": 0.01})),
        ("Leading", "0", json!({"leading": 0.01})),
        ("Leading", "6000", json!({"leading": 5000})),
        ("Tracking", "-2000", json!({"tracking": -1000})),
        ("Tracking", "20000", json!({"tracking": 10000})),
        ("Vertical scale", "5000", json!({"verticalScale": 1000})),
        ("Horizontal scale", "5000", json!({"horizontalScale": 1000})),
        ("Baseline shift", "9000", json!({"baselineShift": 1296})),
        ("Baseline shift", "-9000", json!({"baselineShift": -1296})),
    ]
}

#[test]
fn a_value_outside_a_field_s_range_applies_the_closest_limit_with_one_alert_and_one_history_state() {
    for (field, typed, limit) in cases() {
        let (mut f, app, id) = rig(DOT, "points");
        let (before, steps) = (style(&app.borrow(), id), history(&app.borrow()));
        enter(&mut f, field, typed);
        let after = style(&app.borrow(), id);
        let wanted = twin("points", limit.clone());
        assert_ne!(after, before, "{field} {typed}: the layer changed");
        assert_eq!(after, wanted, "{field} {typed}: the closest limit {limit} is applied");
        assert_eq!(history(&app.borrow()), steps + 1, "{field} {typed}: one history state");
        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "{field} {typed}: one alert: {shown:?}");
        assert!(shown[0].ends_with(CLOSEST), "{field} {typed}: the closest-value alert: {shown:?}");
        let open = crate::dialogs::alerts::alerts(&app.borrow());
        crate::dialogs::testing::confirm(&mut app.borrow_mut(), open[0]).unwrap();
        f.settle();
        assert!(alerts(&app).is_empty(), "{field} {typed}: OK closes the alert");
        assert_eq!(style(&app.borrow(), id), wanted, "{field} {typed}: OK keeps the limit");
    }
}

/// On a layer scaled up, the field's smallest size converts to less than the engine stores: the layer takes the smallest
/// size it can hold instead of keeping the old one (#34701).
#[test]
fn a_size_below_the_range_on_a_layer_scaled_up_applies_the_smallest_size_the_layer_holds() {
    for typed in ["0", "0.01"] {
        let (mut f, app, id) = rig(DOT, "points");
        app.borrow_mut().run("type.edit", json!({"layer": id.0, "transform": [2, 0, 0, 2, 40, 100]})).unwrap();
        f.settle();
        let steps = history(&app.borrow());
        enter(&mut f, "Font size", typed);
        assert_eq!(style(&app.borrow(), id).size_pt, twin("points", json!({"size": 0.01})).size_pt, "{typed}: the smallest size");
        assert_eq!(history(&app.borrow()), steps + 1, "{typed}: one history state");
    }
}

#[test]
fn a_value_in_range_applies_without_an_alert() {
    for (field, typed, props) in [
        ("Font size", "0.01", json!({"size": 0.01})),
        ("Font size", "64", json!({"size": 64})),
        ("Leading", "0.01", json!({"leading": 0.01})),
        ("Tracking", "50", json!({"tracking": 50})),
        ("Baseline shift", "12", json!({"baselineShift": 12})),
    ] {
        let (mut f, app, id) = rig(DOT, "points");
        let steps = history(&app.borrow());
        enter(&mut f, field, typed);
        assert_eq!(style(&app.borrow(), id), twin("points", props), "{field} {typed}: set as typed");
        assert_eq!(history(&app.borrow()), steps + 1, "{field} {typed}: one history state");
        assert!(alerts(&app).is_empty(), "{field} {typed}: no alert: {:?}", alerts(&app));
    }
}

/// The alert writes the range's ends with the region's decimal mark: 0.01 pt is "0,01" in a comma region.
#[test]
fn the_alert_writes_the_limits_with_the_region_s_decimal_mark() {
    for (locale, low, other) in [(DOT, "0.01", "0,01"), (COMMA, "0,01", "0.01")] {
        let (mut f, app, _) = rig(locale, "points");
        enter(&mut f, "Font size", "0");
        let shown = alerts(&app);
        assert_eq!(shown.len(), 1, "{locale}: one alert: {shown:?}");
        assert!(shown[0].contains(low) && !shown[0].contains(other), "{locale}: the minimum written {low}: {shown:?}");
    }
}

/// Size and leading shown in pixels or millimetres keep today's 0.1 pt minimum (not measured there).
#[test]
fn pixels_and_millimetres_keep_the_tenth_of_a_point_minimum() {
    for unit in ["pixels", "mm"] {
        for field in ["Font size", "Leading"] {
            let (mut f, app, id) = rig(DOT, unit);
            enter(&mut f, field, "0");
            let after = style(&app.borrow(), id);
            let points = if field == "Font size" { after.size_pt } else { after.leading_pt.unwrap_or_default() };
            assert!((0.1 - 1e-4..0.2).contains(&points), "{unit} {field}: 0.1 pt stays the minimum, got {points}");
        }
    }
}
