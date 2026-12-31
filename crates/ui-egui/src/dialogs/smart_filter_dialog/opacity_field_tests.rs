//! Smart Filter Blending Options' Opacity (#26620): whole percents from 0 to 100. The field takes digits and minus
//! only, a value typed past the range commits as the closest end with the range alert, titled as the dialog,
//! which stays open, and an arrow step is not typed text.

use craft::behavior::{Codec, Reader};
use craft::i18n::Format;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::tests::{app, smart};
use super::{opacity_codec, open};
use crate::PhotocraftApp;

const ALERT: &str = "An integer between 0 and 100 is required. Closest value inserted.";
/// The dialog of the Box Blur filter that [`app`] applies first.
const TITLE: &str = "Blending Options (Box Blur)";

type H = Harness<'static, Box<PhotocraftApp>>;

/// Blending Options of the first Smart Filter, shown through `dialogs::run`.
fn dialog() -> (H, DialogId, photocraft_doc::LayerId) {
    let (mut app, layer) = app(8, "rgb");
    let id = open(&mut app, layer, 0).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    (h, id, layer)
}

/// The Opacity the open dialog holds; `None` once the dialog closed.
fn opacity(h: &H, id: DialogId) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().number("opacity")
}

/// The text in the Opacity field.
fn shown(h: &H) -> String {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().value().unwrap_or_default()
}

/// Types `text` over the Opacity field's value, a key at a time, without leaving it.
fn type_text(h: &mut H, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(1);
    }
}

fn leave(h: &mut H) {
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// Title and message of each open alert, as the accessibility tree names them.
fn alerts(h: &H) -> Vec<(String, String)> {
    h.query_all_by_role(Role::AlertDialog)
        .map(|alert| {
            let node = alert.accesskit_node();
            (node.label().unwrap_or_default(), node.description().unwrap_or_default())
        })
        .collect()
}

#[test]
fn typed_characters_other_than_digits_are_dropped_from_the_field() {
    let (mut h, ..) = dialog();
    type_text(&mut h, "37.6");
    assert_eq!(shown(&h), "376");
    type_text(&mut h, "4,2");
    assert_eq!(shown(&h), "42");
    type_text(&mut h, "1a2%");
    assert_eq!(shown(&h), "12", "letters and signs other than minus are dropped too");
}

#[test]
fn a_value_past_the_range_takes_the_closest_end_with_the_alert_when_the_field_is_left() {
    for (typed, closest) in [("150", 100.0), ("37.6", 100.0), ("-5", 0.0)] {
        let (mut h, id, _) = dialog();
        type_text(&mut h, typed);
        assert!(alerts(&h).is_empty(), "{typed}: no alert while typing");
        leave(&mut h);
        assert_eq!(alerts(&h), [(TITLE.to_owned(), ALERT.to_owned())], "{typed}");
        assert_eq!(opacity(&h, id), Some(closest), "{typed}: the dialog stays open on the closest end");
    }
}

#[test]
fn ok_on_a_value_past_the_range_alerts_and_keeps_the_dialog_open() {
    for (typed, closest) in [("150", 100.0), ("376", 100.0), ("-5", 0.0)] {
        let (mut h, id, layer) = dialog();
        let before = smart(h.state(), layer).smart_filters[0].opacity;
        type_text(&mut h, typed);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_steps(6);
        assert_eq!(alerts(&h), [(TITLE.to_owned(), ALERT.to_owned())], "{typed}");
        assert_eq!(opacity(&h, id), Some(closest), "{typed}: the dialog stays open on the closest end");
        assert_eq!(smart(h.state(), layer).smart_filters[0].opacity, before, "{typed}: nothing is applied yet");
    }
}

/// Pasted text was not measured, so it keeps what the row did before: a fraction inside the range rounds to the
/// closest whole percent without an alert, and the number is read with the app's decimal mark.
#[test]
fn a_pasted_fraction_inside_the_range_rounds_without_an_alert() {
    // The pasted text and the dialog both read the shared number format, which another test sets for its own run.
    let _format = crate::i18n::lock_shared_number_format();
    let decimal = crate::i18n::framework_i18n().format().separators().0;
    let (mut h, id, _) = dialog();
    type_text(&mut h, "");
    h.event(egui::Event::Paste(format!("37{decimal}6")));
    h.run_steps(2);
    leave(&mut h);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(opacity(&h, id), Some(38.0));
}

/// The row reads a pasted number with the mark of the app's number format, also over a reader that knows no region, as
/// the root env of a dialog opened before the first frame does, and in a region that has digits of its own.
#[test]
fn a_pasted_fraction_is_read_with_the_mark_of_the_apps_number_format() {
    for (region, pasted) in [("de-DE", "37,6"), ("ar-EG", "٣٧٫٦"), ("fa-IR", "۳۷٫۶")] {
        let codec = opacity_codec(Reader::new(), &Format::from_tag(region));
        let kept = codec.filter_draft(pasted);
        assert_eq!(kept, pasted, "{region}: the digits and the decimal mark are kept");
        assert_eq!(codec.parse(&kept, &None), Ok(Some(38.0)), "{region}");
    }
}

#[test]
fn the_ends_of_the_range_commit_without_an_alert() {
    for (typed, kept) in [("0", 0.0), ("100", 100.0)] {
        let (mut h, id, _) = dialog();
        // Start away from the typed end, so the commit is a change.
        type_text(&mut h, "50");
        leave(&mut h);
        type_text(&mut h, typed);
        leave(&mut h);
        assert_eq!(opacity(&h, id), Some(kept), "{typed}");
        assert!(alerts(&h).is_empty(), "{typed}: {:?}", alerts(&h));
    }
    let (mut h, id, layer) = dialog();
    type_text(&mut h, "0");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(6);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
    assert_eq!(opacity(&h, id), None, "OK closed the dialog");
    assert_eq!(smart(h.state(), layer).smart_filters[0].opacity, 0.0);
}

#[test]
fn arrow_steps_move_by_one_and_ten_and_stop_at_the_ends_without_an_alert() {
    let (mut h, id, _) = dialog();
    type_text(&mut h, "50");
    leave(&mut h);
    let step = |h: &mut H, modifiers: Modifiers, key: Key| {
        h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
        h.run_steps(2);
        h.key_press_modifiers(modifiers, key);
        h.run_steps(3);
        leave(h);
        opacity(h, id).expect("the dialog is open")
    };
    // The measured steps of the reference application, each from 50: a Shift step from a value between the tens
    // lands on the next ten, on `main` too.
    let ten = step(&mut h, Modifiers::SHIFT, Key::ArrowUp) - 50.0;
    type_text(&mut h, "50");
    leave(&mut h);
    let one = step(&mut h, Modifiers::NONE, Key::ArrowUp) - 50.0;
    assert_eq!((one, ten), (1.0, 10.0), "Up steps by 1 and Shift+Up by 10");
    for _ in 0..6 {
        step(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    }
    assert_eq!(opacity(&h, id), Some(100.0), "steps stop at the top");
    for _ in 0..12 {
        step(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    }
    assert_eq!(opacity(&h, id), Some(0.0), "steps stop at the bottom");
    assert_eq!(step(&mut h, Modifiers::NONE, Key::ArrowDown), 0.0);
    assert!(alerts(&h).is_empty(), "{:?}", alerts(&h));
}

/// A pasted value that begins with `+` or `/` applies to the value the edit started from, as it did in the inline
/// slider row's number field before the whole-number rule.
#[test]
fn a_pasted_relative_value_applies_to_the_value_the_edit_started_from() {
    for (pasted, expected) in [("+10", 60.0), ("/2", 25.0)] {
        let (mut h, id, _) = dialog();
        type_text(&mut h, "50");
        leave(&mut h);
        type_text(&mut h, "");
        h.event(egui::Event::Paste(pasted.to_owned()));
        h.run_steps(2);
        leave(&mut h);
        assert!(alerts(&h).is_empty(), "{pasted}: {:?}", alerts(&h));
        assert_eq!(opacity(&h, id), Some(expected), "{pasted}");
    }
}
