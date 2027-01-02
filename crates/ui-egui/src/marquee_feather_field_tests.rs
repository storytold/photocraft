//! #16811, #18132, #19768: what the marquee and lasso Feather field reads in a dot region and in a comma region, through
//! the real selection controls and their engine handoff. Each fixture sets its own region, so the machine's does not matter.
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::behavior::geometry::SelectionOperation;
use craft::behavior::kurbo::Rect;
use craft::host::{AppInfo, Host};
use craft::i18n::{Digits, I18n, Region};
use craft::imaging::ui::select::SelectionShape;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::Button;
use craft::ui::contract::{Role, Show as _, ShowContainer as _};
use craft::ui::dialog::{HostedAlert, StackDialog};
use craft::ui::testing::{Fixture, Target};
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type App = Rc<RefCell<Box<PhotocraftApp>>>;

fn rig(locale: &str, tool: Tool) -> (Fixture, App) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":64,"height":48})).unwrap();
    app.ui.tool = tool;
    let app = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&app);
    // Each fixture owns its format; changing a process-global app catalog would race other tests.
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag(locale), Digits::Latin);
    let host = Host::builder(AppInfo { id: "photocraft-feather-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let mut f = Fixture::new(move |ui| {
        crate::i18n::with_language(crate::i18n::Lang::EN, || {
            let mut app = shown.borrow_mut();
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                super::members(&mut app, ui, tool);
            });
            Button::new("Next").show(ui);
            crate::dialogs::run(&mut app, ui);
        });
    });
    f.host(Arc::new(host)).room(egui::vec2(1200.0, 500.0)).settle();
    (f, app)
}

fn field(f: &Fixture) -> Target {
    f.by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|n| f.tree().name_of(n.node).is_some_and(|name| name.trim_end_matches(':') == "Feather"))
        .expect("the Feather field")
}

/// Selects the field's text, types `text` (an empty `text` deletes the selection) and presses `commit`.
fn type_value(f: &mut Fixture, text: &str, commit: Key) {
    let target = field(f);
    f.click(&target).key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        f.key(Key::Delete, Modifiers::NONE);
    } else {
        f.type_text(text);
    }
    f.key(commit, Modifiers::NONE).settle();
}

fn value(app: &App) -> f32 {
    let app = app.borrow();
    app.ui.tool_options.feather(app.ui.tool)
}

fn near(app: &App, expected: f32) {
    assert!((value(app) - expected).abs() < 0.0001, "Feather {}, expected {expected}", value(app));
}

fn alert(app: &App) -> String {
    app.borrow().framework.dialogs.get::<HostedAlert>().expect("a real hosted alert").json_fields().unwrap()["message"].as_str().unwrap().to_owned()
}

fn dismiss(f: &mut Fixture, app: &App) {
    let ok = f.by_label("OK").expect("alert OK");
    f.click(&ok).settle();
    assert!(app.borrow().framework.dialogs.get::<HostedAlert>().is_none());
}

/// Types each text over a Feather of `from` px into one Rectangular Marquee bar. `Some` is the value it commits without
/// an alert; `None` keeps `from` and tells the user.
fn check(locale: &str, cases: &[(f32, &str, Option<f32>)]) {
    let (mut f, app) = rig(locale, Tool::RectMarquee);
    for &(from, text, expected) in cases {
        if from == 10.0 {
            app.borrow_mut().ui.tool_options.set_feather(Tool::RectMarquee, from);
            f.settle();
        } else {
            // Typed, so the edit an operator acts on starts from a committed value.
            let mark = if locale == "de-DE" { "," } else { "." };
            type_value(&mut f, &from.to_string().replace('.', mark), Key::Enter);
        }
        type_value(&mut f, text, Key::Enter);
        let got = value(&app);
        let want = expected.unwrap_or(from);
        assert!((got - want).abs() < 0.0001, "{locale}: `{text}` over {from} px gave {got} px, expected {want} px");
        if expected.is_some() {
            assert!(app.borrow().framework.dialogs.get::<HostedAlert>().is_none(), "{locale}: `{text}` raised an alert");
        } else {
            assert!(alert(&app).contains("previous value was kept"), "{locale}: `{text}` keeps its alert");
            dismiss(&mut f, &app);
        }
    }
}

#[test]
fn a_dot_region_reads_its_own_mark_groups_thousands_and_takes_a_lone_comma_as_zero() {
    check(
        "en-US",
        &[
            // Its own mark: tenths, rounded.
            (10.0, "2.5", Some(2.5)),
            (10.0, "0.05", Some(0.1)),
            (10.0, "0.15", Some(0.2)),
            (10.0, "0.25 px", Some(0.3)),
            (10.0, "0.04", Some(0.0)),
            (10.0, "999.99", Some(1000.0)),
            // A value outside 0 to 1000 is clamped silently (#19768).
            (10.0, "-3", Some(0.0)),
            (10.0, "1001", Some(1000.0)),
            // The other decimal mark groups thousands before exactly three digits and is 0 px elsewhere, also after an operator
            // (#19768). Before three digits but after a lone zero it is the decimal mark.
            (10.0, "2,5", Some(0.0)),
            (10.0, "0,1", Some(0.0)),
            (10.0, "12,50", Some(0.0)),
            (10.0, "*2,5", Some(0.0)),
            (10.0, "/2,5", Some(0.0)),
            (10.0, "1,000", Some(1000.0)),
            (10.0, "1, 000", Some(1000.0)),
            (10.0, "0,125", Some(0.1)),
            // Grouped digits after an operator act on the value the edit started from.
            (0.5, "*1,000", Some(500.0)),
            (500.0, "/1,000", Some(0.5)),
            // Digits of any script group; one number mixing two sets is refused.
            (10.0, "\u{661},\u{660}\u{660}\u{660}", Some(1000.0)),
            (10.0, "\u{661},0\u{660}\u{660}", None),
            // A percentage reads as pixels (#19768); with a space or a sign it is refused.
            (10.0, "50%", Some(50.0)),
            (10.0, "50 %", None),
            (10.0, "+50%", None),
            (10.0, "-50%", None),
        ],
    );
}

#[test]
fn a_comma_region_reads_a_period_as_zero_unless_it_groups_and_keeps_exponents_units_and_products() {
    check(
        "de-DE",
        &[
            (10.0, "2,5", Some(2.5)),
            (10.0, "0,05", Some(0.1)),
            (10.0, "-3", Some(0.0)),
            (10.0, "3 px", Some(3.0)),
            (10.0, "5 pixels", Some(5.0)),
            (10.0, "4,5px", Some(4.5)),
            (10.0, "2*3", Some(6.0)),
            // #18132: an exponent scales, an emptied field is 0, a number with a period is 0.
            (10.0, "1e2", Some(100.0)),
            (10.0, "2,5E1", Some(25.0)),
            (10.0, "5e-1", Some(0.5)),
            (10.0, "", Some(0.0)),
            (10.0, "2.5", Some(0.0)),
            (10.0, "2.55", Some(0.0)),
            (10.0, "0.5", Some(0.0)),
            (10.0, "*2.5", Some(0.0)),
            // #19768: a period before three digits groups, except after a lone zero when that period is the number's only mark.
            (10.0, "1.000", Some(1000.0)),
            (10.0, "1. 000", Some(1000.0)),
            (10.0, "\u{661}.\u{660}\u{660}\u{660}", Some(1000.0)),
            (0.5, "*1.000", Some(500.0)),
            (10.0, "0.125", Some(0.0)),
            (10.0, "0.125,5", Some(125.5)),
            (10.0, "0.125.000", Some(1000.0)),
            (10.0, "50%", Some(50.0)),
            (10.0, "50 %", None),
            (10.0, "-50%", None),
        ],
    );
}

#[test]
fn arrows_take_tenths_and_shift_arrows_add_whole_pixels() {
    let (mut f, app) = rig("de-DE", Tool::EllipseMarquee);
    type_value(&mut f, "10", Key::Enter);
    f.click(&field(&f));
    for (key, modifiers, expected) in [
        (Key::ArrowUp, Modifiers::NONE, 10.1),
        (Key::ArrowUp, Modifiers::SHIFT, 11.1),
        (Key::ArrowDown, Modifiers::NONE, 11.0),
        (Key::ArrowDown, Modifiers::SHIFT, 10.0),
    ] {
        f.key(key, modifiers).settle();
        near(&app, expected);
    }
    assert!(app.borrow().framework.dialogs.get::<HostedAlert>().is_none());
}

#[test]
fn invalid_pixels_restore_the_previous_value_on_enter_or_focus_loss() {
    let (mut f, app) = rig("de-DE", Tool::Lasso);
    type_value(&mut f, "7,5", Key::Enter);
    // Letters no unit holds are tool keys (#18133); `x` is a unit letter that makes no number.
    for (text, commit) in [("x", Key::Enter), ("1 cm", Key::Tab), ("10 mm", Key::Enter), ("x", Key::Tab)] {
        type_value(&mut f, text, commit);
        near(&app, 7.5);
        let message = alert(&app);
        assert!(message.contains("previous value was kept") && message.contains("0,0"), "{message}");
        dismiss(&mut f, &app);
    }
}

#[test]
fn the_selection_commit_uses_the_fractional_radius_from_the_field() {
    let (mut f, app) = rig("de-DE", Tool::RectMarquee);
    type_value(&mut f, "2,5", Key::Enter);
    crate::canvas::tools::selection::run_commit(
        &mut app.borrow_mut(),
        Tool::RectMarquee,
        SelectionShape::Rectangle(Rect::new(8.0, 8.0, 28.0, 24.0)),
        SelectionOperation::New,
    );
    let got = app.borrow().session.active().unwrap().doc.selection.clone();
    let mut expected = photocraft_engine::Session::new();
    expected.execute("file.new", json!({"width":64,"height":48})).unwrap();
    let params = json!({"x":8,"y":8,"width":20,"height":16,"mode":"replace","ellipse":false,"antiAlias":true,"feather":2.5});
    expected.execute("select.rect", params.clone()).unwrap();
    assert!(got == expected.active().unwrap().doc.selection, "the tool handoff preserves the fractional radius");
    let mut sharp = params;
    sharp["feather"] = json!(0.0);
    expected.execute("select.rect", sharp).unwrap();
    assert!(got != expected.active().unwrap().doc.selection, "the radius changes the resulting selection");
}
