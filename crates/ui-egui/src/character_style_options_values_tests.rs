//! Values typed into the number fields of Character Style Options (#28054): their ranges and rounding, typed `Auto`,
//! the two alerts and the Shift steps of the size.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::type_panels_ui::{options_dialog, styles};
use crate::type_tool::character_panel;

type Window = Harness<'static, Box<PhotocraftApp>>;

const TITLE: &str = "Character Style Options";
const CLOSEST: &str = "Closest value inserted.";
const RESTORED: &str = "Restored last valid value.";

/// What stands beside the dialogs.
#[derive(Clone, Copy, PartialEq)]
enum Beside {
    CharacterStyles,
    ParagraphStyles,
    Character,
}

/// A panel and the dialogs over one 30 pt type layer at 72 ppi and a style "Strong" that sets `attrs`; the style's id.
fn window(beside: Beside, attrs: Value) -> (Window, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("file.new", json!({"width": 300, "height": 160, "resolution": 72})).unwrap();
    app.sync_views();
    let paragraph = beside == Beside::ParagraphStyles;
    let new = if paragraph { "type.paragraphStyle.new" } else { "type.characterStyle.new" };
    let style = app.run(new, json!({"name": "Strong", "fromSelection": false, "attrs": attrs})).unwrap()["id"].as_u64().unwrap();
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "One", "size": 30})).unwrap()["layer"].clone();
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 1000.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            match beside {
                Beside::Character => character_panel(app, ui, false),
                _ => styles::panel(app, ui, paragraph),
            }
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    (h, u32::try_from(style).unwrap())
}

/// The options of a character style that sets `attrs`, on the page of its row Baseline shift or on the first one.
fn options(page: &str, attrs: Value) -> Window {
    let (mut h, style) = window(Beside::CharacterStyles, attrs);
    let id = options_dialog::open(h.state_mut(), style).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "page", json!(page)).unwrap();
    h.run_steps(4);
    h
}

/// A style that sets every number field of the first page.
fn basic() -> Window {
    options("basic", json!({"size_pt": 21, "leading_pt": 40, "tracking": 0, "kerning": 0}))
}

/// The attributes the pending style sets.
fn pending(h: &Window) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let fields = open.into_iter().find(|open| open.key.as_deref() == Some(options_dialog::KEY)).and_then(|open| open.fields);
    fields.expect("the options are open")["attrs"].clone()
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_else(|| panic!("a number: {value}"))
}

fn history(h: &Window) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The titles of the shown alerts and the messages `ui.inspect` lists.
fn alerts(h: &Window) -> (Vec<String>, Vec<String>) {
    let titles = h.query_all_by_role(Role::AlertDialog).filter_map(|n| n.accesskit_node().label()).collect();
    let open = h.state().framework.dialogs.open_dialogs();
    (titles, open.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect())
}

fn focus(h: &mut Window, field: &str) {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == field);
    let at = h.query_all_by_role(Role::SpinButton).find(named).unwrap_or_else(|| panic!("{field}")).rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Types `text` over what `field` holds and leaves with `key`.
fn enter(h: &mut Window, field: &str, text: &str, key: Key) {
    focus(h, field);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text(text.to_owned()));
    h.run_steps(2);
    h.key_press(key);
    h.run_steps(6);
}

fn close_alert(h: &mut Window) {
    h.get_by_role(Role::AlertDialog).get_by_label("OK").click();
    h.run_steps(4);
    assert_eq!(alerts(h).0.len(), 0, "OK closes the alert");
}

#[test]
fn a_value_out_of_range_takes_the_nearest_limit_with_one_alert_that_names_the_range() {
    let cases: [(&str, &str, &str, &[(&str, f64)], [&str; 2]); 5] = [
        ("basic", "Font size", "size_pt", &[("2000", 1296.0), ("0", 0.01)], ["0.01", "1296"]),
        ("basic", "Leading", "leading_pt", &[("6000", 5000.0), ("0", 0.01)], ["0.01", "5000"]),
        ("basic", "Tracking", "tracking", &[("-2000", -1000.0), ("20000", 10000.0)], ["1000", "10000"]),
        ("basic", "Kerning", "kern", &[("20000", 10000.0)], ["1000", "10000"]),
        ("advanced", "Baseline shift", "baseline_shift_pt", &[("9000", 1296.0), ("-9000", -1296.0)], ["1296", "1296"]),
    ];
    for (page, field, attr, entries, ends) in cases {
        let mut h = if page == "basic" { basic() } else { options(page, json!({"baseline_shift_pt": 0})) };
        for ((typed, limit), key) in entries.iter().zip([Key::Enter, Key::Tab]) {
            enter(&mut h, field, typed, key);
            assert!((number(&pending(&h)[attr]) - limit).abs() < 1e-6, "{field} {typed}: {}", pending(&h));
            let (titles, messages) = alerts(&h);
            assert_eq!(titles, [TITLE], "{field} {typed}: {messages:?}");
            assert_eq!(messages.len(), 1, "{field} {typed}: {messages:?}");
            let plain: String = messages[0].chars().filter(|c| !matches!(c, ',' | '\u{a0}')).collect();
            assert!(plain.ends_with(CLOSEST) && ends.iter().all(|end| plain.contains(end)), "{field} {typed}: {messages:?}");
            close_alert(&mut h);
            assert!((number(&pending(&h)[attr]) - limit).abs() < 1e-6, "{field} {typed}: the limit stays after OK");
        }
    }
}

#[test]
fn text_that_is_no_size_gives_the_last_size_back_with_the_invalid_entry_alert() {
    for key in [Key::Enter, Key::Tab] {
        let mut h = basic();
        let (steps, attrs) = (history(&h), pending(&h));
        enter(&mut h, "Font size", "abc", key);
        let (titles, messages) = alerts(&h);
        assert_eq!(titles, [TITLE], "{key:?}: {messages:?}");
        assert!(messages.len() == 1 && messages[0].starts_with("Invalid numeric entry.") && messages[0].ends_with(RESTORED), "{key:?}: {messages:?}");
        close_alert(&mut h);
        assert_eq!((pending(&h), history(&h)), (attrs, steps), "{key:?}: the style is unchanged");
    }
}

#[test]
fn values_in_range_show_no_alert_and_tracking_is_whole() {
    let mut h = basic();
    for (field, typed, attr, value) in [
        ("Font size", "0.01", "size_pt", 0.01),
        ("Font size", "1296", "size_pt", 1296.0),
        ("Leading", "0.01", "leading_pt", 0.01),
        ("Tracking", "12.5", "tracking", 13.0),
        ("Tracking", "-1000", "tracking", -1000.0),
    ] {
        enter(&mut h, field, typed, Key::Enter);
        assert!((number(&pending(&h)[attr]) - value).abs() < 1e-6, "{field} {typed}: {}", pending(&h));
        assert!(alerts(&h).0.is_empty(), "{field} {typed}: {:?}", alerts(&h));
    }
}

#[test]
fn leading_reads_and_takes_auto() {
    let mut h = basic();
    let auto = |h: &Window| {
        let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Leading");
        h.query_all_by_role(Role::SpinButton).find(named).expect("Leading").accesskit_node().value()
    };
    assert_ne!(auto(&h).as_deref(), Some("(Auto)"));
    enter(&mut h, "Leading", "Auto", Key::Tab);
    assert_eq!(pending(&h).get("leading_pt"), Some(&Value::Null), "automatic, and still set by the style");
    assert_eq!(auto(&h).as_deref(), Some("(Auto)"));
    assert!(alerts(&h).0.is_empty());
}

#[test]
fn shift_up_and_down_change_the_size_by_ten_and_stop_at_the_limits() {
    let mut h = basic();
    focus(&mut h, "Font size");
    let mut step = |key: Key| {
        h.key_press_modifiers(Modifiers::SHIFT, key);
        h.run_steps(4);
        number(&pending(&h)["size_pt"])
    };
    assert_eq!(step(Key::ArrowUp), 31.0);
    assert_eq!(step(Key::ArrowDown), 21.0);
    assert_eq!([step(Key::ArrowDown), step(Key::ArrowDown)], [11.0, 1.0]);
    assert!((step(Key::ArrowDown) - 0.01).abs() < 1e-6, "the low end");
    let mut h = options("basic", json!({"size_pt": 1290}));
    focus(&mut h, "Font size");
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.run_steps(4);
    assert_eq!(number(&pending(&h)["size_pt"]), 1296.0, "the high end");
}

#[test]
fn the_paragraph_style_options_and_the_character_panel_keep_their_fields() {
    let (mut h, style) = window(Beside::ParagraphStyles, json!({"size": 21}));
    h.state_mut().ui.type_panels.options = Some((true, style));
    h.run_steps(4);
    let stored = |h: &Window| json!(h.state().session.active().unwrap().doc.text_styles.paragraph.iter().find(|s| s.id == style).unwrap());
    enter(&mut h, "Font size", "0", Key::Enter);
    assert!(stored(&h).to_string().contains("\"size_pt\":0.1"), "{}", stored(&h));
    enter(&mut h, "Font size", "abc", Key::Enter);
    assert!(alerts(&h).0.is_empty(), "the paragraph options raise no alert: {:?}", alerts(&h));

    let (mut h, _) = window(Beside::Character, json!({}));
    enter(&mut h, "Font size", "2000", Key::Enter);
    assert_eq!(alerts(&h).0, ["PhotoCraft"], "the Character panel's alert keeps its title");
}
