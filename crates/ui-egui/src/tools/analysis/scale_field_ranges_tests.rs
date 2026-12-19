//! #17412: the supported Measurement Scale field limits, hosted commit alerts and UI-only precision normalization.
//! Legacy display-only clamping and strict numeric character filtering remain outside the pinned form API.
use std::cell::Cell;

use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::env::Env;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

const COMMAND: &str = "image.analysis.setMeasurementScale";
type H = Harness<'static, Box<PhotocraftApp>>;
thread_local! {
    static MARK: Cell<char> = const { Cell::new('.') };
    static GROUP: Cell<Option<char>> = const { Cell::new(None) };
}

fn open(width: u32, height: u32, scale: Option<Value>) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": width, "height": height})).unwrap();
    if let Some(scale) = scale {
        app.run(COMMAND, scale).unwrap();
    }
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app| {
            let (decimal, group) = Env::of(ui).format().separators();
            MARK.set(decimal);
            GROUP.set(group);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(6);
    h
}

fn fields(h: &H) -> &DialogFields {
    h.state().framework.dialogs.get::<HostedParamDialog>().expect("Measurement Scale is open").fields()
}

fn input<'a>(h: &'a H, role: Role, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(role).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label)).expect("the field")
}

fn type_and_tab(h: &mut H, role: Role, label: &str, text: &str) {
    input(h, role, label).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn alert(h: &H) -> Option<String> {
    h.state()
        .framework
        .dialogs
        .open_dialogs()
        .iter()
        .find(|d| d.key.as_deref() == Some("alert"))
        .and_then(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string))
}

fn dismiss_alert(h: &mut H) {
    let ids: Vec<_> = h.state().framework.dialogs.open_dialogs().iter().filter(|d| d.key.as_deref() == Some("alert")).map(|d| d.id).collect();
    for id in ids {
        h.state_mut().framework.dialogs.close_by_id(id);
    }
    h.run_steps(3);
}

fn localized(text: &str) -> String {
    text.replace('.', &MARK.get().to_string())
}

/// Ignore only this environment's grouping mark between digits, retaining decimal spelling and the full message.
fn ungrouped_alert(text: &str) -> String {
    let mut written = String::new();
    let mut chars = text.chars().peekable();
    let mut previous = None;
    while let Some(c) = chars.next() {
        let grouping =
            Some(c) == GROUP.get() && c != MARK.get() && previous.is_some_and(|c: char| c.is_ascii_digit()) && chars.peek().is_some_and(char::is_ascii_digit);
        if !grouping {
            written.push(c);
        }
        previous = Some(c);
    }
    written
}

#[test]
fn document_diagonal_floor_is_exact_and_widened_before_squaring() {
    for (width, height, expected) in [(400, 300, 500.0), (1000, 1000, 1414.0), (100, 50, 111.0), (0, 0, 1.0)] {
        assert_eq!(super::pixel_length_limit(width, height), expected);
    }
    let floor = super::pixel_length_limit(u32::MAX, u32::MAX) as u128;
    let square = 2 * u128::from(u32::MAX).pow(2);
    assert!(floor * floor <= square && (floor + 1) * (floor + 1) > square);
}

#[test]
fn pixel_lengths_commit_whole_and_raise_the_real_titled_alert() {
    for (width, height, max) in [(400, 300, 500), (1000, 1000, 1414), (100, 50, 111)] {
        let mut h = open(width, height, None);
        for (typed, expected) in [("0".into(), 1.0), ("-5".into(), 1.0), (localized("2.5"), 3.0), ((max + 1).to_string(), f64::from(max))] {
            type_and_tab(&mut h, Role::SpinButton, "Pixel Length", &typed);
            assert_eq!(fields(&h).number("pixelLength"), Some(expected), "{width}x{height}, {typed}");
            let message = alert(&h).expect("committing an invalid integer opens the actual range alert");
            assert!(ungrouped_alert(&message).contains(&format!("An integer between 1 and {max} is required.")), "{message}");
            assert!(message.contains("Closest value inserted."), "{message}");
            let titles: Vec<_> = h.query_all_by_role(Role::Dialog).chain(h.query_all_by_role(Role::AlertDialog)).map(|n| n.accesskit_node().label()).collect();
            assert_eq!(titles, vec![Some("Measurement Scale".into()), Some("Measurement Scale".into())]);
            // The scale form's OK and exactly one additional alert OK.
            assert_eq!(h.query_all_by_role(Role::Button).filter(|n| n.accesskit_node().label().as_deref() == Some("OK")).count(), 2);
            dismiss_alert(&mut h);
        }
        type_and_tab(&mut h, Role::SpinButton, "Pixel Length", &max.to_string());
        assert_eq!(alert(&h), None);
    }
}

#[test]
fn logical_bounds_alert_and_changed_value_rounds_only_at_ui_finish() {
    let mut h = open(400, 300, None);
    for (typed, expected) in [("0", 0.0001), ("-2", 0.0001), ("10001", 10000.0)] {
        type_and_tab(&mut h, Role::SpinButton, "Logical Length", typed);
        assert_eq!(fields(&h).number("logicalLength"), Some(expected));
        let message = alert(&h).expect("logical bounds raise the hosted alert");
        // The pinned shared alert trims trailing zeros. Its measured fixed-four-place upper bound spelling
        // remains a #17412 gap; this regression checks the real supported bounds/alert path, not that parity.
        assert_eq!(ungrouped_alert(&message), format!("A number between {} and 10000 is required. Closest value inserted.", localized("0.0001")));
        dismiss_alert(&mut h);
    }
    type_and_tab(&mut h, Role::SpinButton, "Logical Length", &localized("2.123456"));
    assert_eq!(alert(&h), None, "ordinary precision rounding has no alert");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().doc.measurement.scale.logical_length, 2.1235);
}

#[test]
fn units_typing_and_paste_keep_the_first_64_characters() {
    for text in ["x".repeat(90), "é".repeat(90)] {
        let mut h = open(400, 300, None);
        // Keep scalar-vs-byte coverage independent of optional system/CJK fonts.
        assert!(h.ctx.fonts_mut(|fonts| fonts.has_glyphs(&egui::FontId::proportional(14.0), &text)));
        type_and_tab(&mut h, Role::TextInput, "Logical Units", &text);
        assert_eq!(fields(&h).text("units"), Some(text.chars().take(64).collect::<String>().as_str()));
        input(&h, Role::TextInput, "Logical Units").click();
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Paste(text.clone()));
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(3);
        assert_eq!(fields(&h).text("units"), Some(text.chars().take(64).collect::<String>().as_str()));
    }
}

#[test]
fn untouched_legacy_values_and_direct_engine_precision_are_preserved() {
    let mut h = open(400, 300, Some(json!({"pixelLength": 1000.0, "logicalLength": 10001.123456, "units": "cm"})));
    let steps = h.state().session.active().unwrap().history.past_len();
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let doc = h.state().session.active().unwrap();
    assert_eq!(doc.doc.measurement.scale.pixel_length, 1000.0);
    assert_eq!(doc.doc.measurement.scale.logical_length, 10001.123456);
    assert_eq!(doc.history.past_len(), steps);
    h.state_mut().run(COMMAND, json!({"pixelLength": 2000.5, "logicalLength": 2.123456, "units": "mm"})).unwrap();
    let scale = &h.state().session.active().unwrap().doc.measurement.scale;
    assert_eq!((scale.pixel_length, scale.logical_length), (2000.5, 2.123456));
}

#[test]
fn finish_rounding_preserves_unchanged_precision_and_only_rounds_in_range_edits() {
    assert_eq!(super::committed_logical_length(2.123456, Some(1.0)), 2.1235);
    assert_eq!(super::committed_logical_length(2.123456, Some(2.123456)), 2.123456);
    assert_eq!(super::committed_logical_length(10001.123456, Some(1.0)), 10001.123456);
    assert_eq!(super::committed_logical_length(0.0001, Some(1.0)), 0.0001);
    assert_eq!(super::committed_logical_length(10000.0, Some(1.0)), 10000.0);
}
