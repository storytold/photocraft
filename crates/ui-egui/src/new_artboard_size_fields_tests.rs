//! #25783: New Artboard's Width and Height take 4 to 32000 px (a value outside is clamped when the
//! field is left), show a px suffix and read px, cm, mm, in, pt and pica at the document's
//! resolution, rounded to whole pixels; text that is no size keeps the field's value. The command
//! called directly still refuses a size of 0 or less.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

const CMD: &str = "layer.new.artboard";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 600 x 400 px document at `ppi` with no artboard, and New Artboard open from the menu.
fn dialog_at(ppi: f32) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    app.session
        .edit("ppi", |doc, _| {
            doc.resolution_dpi = ppi;
            Ok(())
        })
        .unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, CMD, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).expect("the dialog is open");
    h.run_steps(4);
    (h, id)
}

fn dialog() -> (H, DialogId) {
    dialog_at(72.0)
}

fn number(h: &H, id: DialogId, key: &str) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(|d| d.fields().number(key))
}

/// Types `text` into the number field labelled `name` and leaves it with Tab.
fn type_and_tab(h: &mut H, name: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// Presses the dialog's OK and returns the size of the newest artboard.
fn ok_board_size(h: &mut H, id: DialogId) -> (u32, u32) {
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "OK made the board: {}", h.state().ui.status);
    let st = h.state().session.active().unwrap();
    let boards = st.doc.artboards();
    let (_, _, board) = boards.last().expect("OK made an artboard");
    (board.rect.width(), board.rect.height())
}

#[test]
fn width_and_height_clamp_to_4_to_32000_when_left() {
    // (field, key, typed, kept)
    for (name, key, typed, kept) in [
        ("Width", "width", "99999", 32_000.0),
        ("Width", "width", "1", 4.0),
        ("Height", "height", "0", 4.0),
        ("Height", "height", "-5", 4.0),
        ("Height", "height", "300", 300.0),
    ] {
        let (mut h, id) = dialog();
        type_and_tab(&mut h, name, typed);
        assert_eq!(number(&h, id, key), Some(kept), "{name} {typed}");
    }
}

#[test]
fn ok_with_a_size_of_0_makes_a_4_px_board_instead_of_an_error() {
    let (mut h, id) = dialog();
    type_and_tab(&mut h, "Width", "0");
    type_and_tab(&mut h, "Height", "-5");
    assert_eq!(ok_board_size(&mut h, id), (4, 4));
}

#[test]
fn the_fields_show_a_px_suffix() {
    let (h, _) = dialog();
    for name in ["Width", "Height"] {
        let field = h
            .query_all_by_role(Role::SpinButton)
            .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
            .unwrap_or_else(|| panic!("the {name} field"));
        let value = field.accesskit_node().value().map(|v| v.to_string());
        assert!(value.as_deref().is_some_and(|v| v.contains("px")), "{name} shows px: {value:?}");
    }
}

#[test]
fn length_units_convert_at_the_document_resolution() {
    // At 72 ppi an inch is 72 px, a point (72 to the inch) 1 px and a pica 12 px; cm and mm round to whole pixels.
    let cm = |n: f64| (n / 2.54 * 72.0).round();
    for (name, key, typed, kept) in [
        ("Width", "width", "300 px", 300.0),
        ("Width", "width", "1 in", 72.0),
        ("Height", "height", "2 cm", cm(2.0)),
        ("Height", "height", "50 mm", cm(5.0)),
        ("Width", "width", "36 pt", 36.0),
        ("Height", "height", "2 pica", 24.0),
    ] {
        let (mut h, id) = dialog();
        let before = number(&h, id, key);
        type_and_tab(&mut h, name, typed);
        let got = number(&h, id, key);
        assert_eq!(got, Some(kept), "{name} {typed}");
        assert_ne!(got, before, "{name} {typed} changed the field");
    }
    // The same inch at 150 ppi is 150 px: the document's resolution, not a fixed one.
    let (mut h, id) = dialog_at(150.0);
    type_and_tab(&mut h, "Width", "1 in");
    assert_eq!(number(&h, id, "width"), Some(150.0), "1 in at 150 ppi");
}

#[test]
fn fractions_round_to_whole_pixels() {
    for (name, key, typed, kept) in [("Width", "width", "120.6", 121.0), ("Height", "height", "120.4", 120.0)] {
        let (mut h, id) = dialog();
        type_and_tab(&mut h, name, typed);
        let got = number(&h, id, key).unwrap();
        assert_eq!(got.fract(), 0.0, "{name} {typed}: {got} is a whole number");
        assert_eq!(got, kept, "{name} {typed}");
    }
}

#[test]
fn ok_makes_the_board_at_the_converted_size() {
    let (mut h, id) = dialog();
    type_and_tab(&mut h, "Width", "1 in");
    type_and_tab(&mut h, "Height", "2 cm");
    let (w, h_px) = ok_board_size(&mut h, id);
    assert_eq!(w, 72, "1 in at 72 ppi");
    assert_eq!(f64::from(h_px), (2.0_f64 / 2.54 * 72.0).round(), "2 cm at 72 ppi");
}

#[test]
fn text_that_is_no_size_keeps_the_previous_value() {
    for (name, key) in [("Width", "width"), ("Height", "height")] {
        let (mut h, id) = dialog();
        type_and_tab(&mut h, name, "300");
        type_and_tab(&mut h, name, "abc");
        assert_eq!(number(&h, id, key), Some(300.0), "{name} abc keeps 300");
    }
}

/// Scripts are not clamped: the command called with a size of 0 or less still refuses it.
#[test]
fn the_command_called_directly_still_refuses_a_size_of_0_or_less() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    for (w, h) in [(0, 100), (100, -5)] {
        let before = app.session.active().unwrap().doc.artboards().len();
        let result = app.session.execute(CMD, json!({"width": w, "height": h}));
        assert!(result.is_err(), "{w} x {h} is refused: {result:?}");
        assert_eq!(app.session.active().unwrap().doc.artboards().len(), before, "{w} x {h} made no board");
    }
}
