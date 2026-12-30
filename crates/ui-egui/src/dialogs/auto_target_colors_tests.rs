//! #28046: the target colour swatches of Auto Color Correction Options. Shadows, Midtones and Highlights open at
//! black, middle gray and white; a click opens the colour picker titled for its target, whose OK sets the target and
//! whose Cancel keeps it. With Enhance Brightness and Contrast they are greyed and empty. OK runs Auto aimed at the
//! targets: the input levels widen and the outputs stay. Grayscale and Lab documents show Shadows and Highlights only.

use craft::ui::dialog::{DialogId, StackDialog as _};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::adjust_editors::AdjustValue;
use crate::dialogs::auto_color_options::AutoOptionsDialog;
use crate::{PhotocraftApp, adjust_dialog, dialogs};

type H = Harness<'static, Box<PhotocraftApp>>;

const SWATCHES: [(&str, &str, &str); 3] = [
    ("Shadows", "#000000", "Color Picker (Target Shadow Color)"),
    ("Midtones", "#808080", "Color Picker (Target Midtone Color)"),
    ("Highlights", "#ffffff", "Color Picker (Target Highlight Color)"),
];

/// The issue's 340 x 120 document: 17 colour strips on top, strip i = (60+6i, 50+5i, 30+4i), and 17 gray strips 70+5i
/// below, except strip 8 = (130,110,100).
fn issue_document(session: &mut photocraft_engine::Session) {
    for i in 0..17 {
        let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
        let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
        for (y, [r, g, b]) in [(0, top), (60, bottom)] {
            session.execute("select.rect", json!({"x": 20 * i, "y": y, "width": 20, "height": 60})).unwrap();
            session.execute("edit.fill", json!({"color": format!("#{r:02x}{g:02x}{b:02x}")})).unwrap();
        }
    }
    session.execute("select.deselect", json!({})).unwrap();
}

/// The Levels dialog over a `mode` document painted by `paint`, with Auto Color Correction Options open over it.
fn options_dialog(mode: &str, paint: impl FnOnce(&mut photocraft_engine::Session)) -> (H, DialogId) {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 340, "height": 120, "mode": mode})).unwrap();
    paint(&mut session);
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = adjust_dialog::open(h.state_mut(), "image.adjustments.levels").unwrap();
    h.run_steps(5);
    h.get_by_role_and_label(Role::Button, "Options…").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_open::<AutoOptionsDialog>(), "Options… opened the dialog");
    (h, id)
}

fn choose(h: &mut H, algorithm: &str) {
    h.get_by_role_and_label(Role::RadioButton, algorithm).click();
    h.run_steps(4);
}

fn fields(h: &H) -> Value {
    h.state().framework.dialogs.get::<AutoOptionsDialog>().and_then(|d| d.json_fields()).expect("the options dialog")
}

fn set(h: &mut H, field: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let r = h.state_mut().framework.dialogs.get_mut::<AutoOptionsDialog>().expect("the options dialog").set_json_field(&ctx, field, value);
    h.run_steps(3);
    r
}

fn swatch_value(h: &H, label: &str) -> String {
    h.get_by_role_and_label(Role::ColorWell, label).accesskit_node().value().unwrap_or_default().to_string()
}

fn swatch_enabled(h: &H, label: &str) -> bool {
    !h.get_by_role_and_label(Role::ColorWell, label).accesskit_node().is_disabled()
}

/// The Levels dialog's rows as (input black, gamma, input white): the composite, then red, green and blue.
fn rows(h: &H, id: DialogId) -> Vec<(f64, f64, f64)> {
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).expect("the Levels dialog is open").value().value else {
        panic!("a Levels value")
    };
    levels.iter().map(|row| (row.in_black, row.gamma, row.in_white)).collect()
}

fn outputs(h: &H, id: DialogId) -> Vec<(f64, f64)> {
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).expect("the Levels dialog is open").value().value else {
        panic!("a Levels value")
    };
    levels.iter().map(|row| (row.out_black, row.out_white)).collect()
}

fn ok(h: &mut H) {
    let id = h.state().framework.dialogs.get::<AutoOptionsDialog>().map(|d| d.id()).expect("the options dialog");
    dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(6);
}

#[test]
fn three_swatches_open_at_their_defaults_and_are_greyed_and_empty_with_brightness_and_contrast() {
    let (mut h, _) = options_dialog("rgb", issue_document);
    // Enhance Brightness and Contrast is the default algorithm.
    for (label, ..) in SWATCHES {
        assert!(!swatch_enabled(&h, label), "{label} is greyed");
        assert_eq!(swatch_value(&h, label), "Empty", "{label} is shown empty");
    }
    for algorithm in ["Enhance Monochromatic Contrast", "Enhance Per Channel Contrast"] {
        choose(&mut h, algorithm);
        for (label, default, _) in SWATCHES {
            assert!(swatch_enabled(&h, label), "{algorithm}: {label} is enabled");
            assert_eq!(swatch_value(&h, label), default, "{algorithm}: {label}");
        }
    }
    let tops: Vec<f32> = SWATCHES.iter().map(|(label, ..)| h.get_by_role_and_label(Role::ColorWell, label).rect().top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "Shadows, Midtones, Highlights top to bottom: {tops:?}");
}

#[test]
fn each_swatch_opens_its_titled_picker_whose_ok_sets_the_target_and_cancel_keeps_it() {
    for (label, default, title) in SWATCHES {
        let (mut h, _) = options_dialog("rgb", issue_document);
        choose(&mut h, "Enhance Per Channel Contrast");
        let key = format!("target{label}");

        h.get_by_role_and_label(Role::ColorWell, label).click();
        h.run_steps(4);
        let picker = crate::color_picker_ui::top(h.state()).unwrap_or_else(|| panic!("{label} opens the colour picker"));
        assert!(h.query_all_by_label(title).next().is_some(), "{label}: the picker is titled {title}");
        crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#14283c");
        dialogs::testing::cancel(h.state_mut(), picker).unwrap();
        h.run_steps(4);
        assert_eq!(swatch_value(&h, label), default, "{label}: Cancel keeps the target");

        h.get_by_role_and_label(Role::ColorWell, label).click();
        h.run_steps(4);
        let picker = crate::color_picker_ui::top(h.state()).expect("the picker opens again");
        crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#14283c");
        dialogs::testing::confirm(h.state_mut(), picker).unwrap();
        h.run_steps(4);
        assert_eq!(fields(&h)[&key], json!([20, 40, 60]), "{label}: OK sets the target");
        assert_eq!(swatch_value(&h, label), "#14283c", "{label}: the swatch shows it");
        assert!(h.state().framework.dialogs.is_open::<AutoOptionsDialog>(), "{label}: the options dialog stays open");
    }
}

/// The measured case through the dialog: Enhance Per Channel Contrast with Shadows (20,30,40) and Highlights
/// (240,230,220) sets Red 51 / 163 and, by the same line, Green 35 / 163 and Blue 3 / 173, within 1 level; the
/// outputs stay 0 / 255.
#[test]
fn ok_aims_the_ends_at_the_targets_and_keeps_the_outputs() {
    let (mut h, id) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Per Channel Contrast");
    set(&mut h, "targetShadows", json!([20, 30, 40])).unwrap();
    set(&mut h, "targetHighlights", json!("#f0e6dc")).unwrap();
    ok(&mut h);
    let got = rows(&h, id);
    assert_eq!(got[0], (0.0, 1.0, 255.0), "the composite stays");
    for ((black, _, white), (want_black, want_white)) in got[1..].iter().zip([(51.0, 163.0), (35.0, 163.0), (3.0, 173.0)]) {
        assert!((black - want_black).abs() <= 1.0 && (white - want_white).abs() <= 1.0, "{got:?}");
    }
    assert!(outputs(&h, id).iter().all(|o| *o == (0.0, 255.0)), "{:?}", outputs(&h, id));
}

/// Black and white as targets give the rows of today, with both contrast algorithms; coloured targets with
/// Monochromatic contrast aim each channel from the same ends. Today's rows: every strip holds 1,200 samples, so a
/// 0.1 % clip (40 samples) leaves none out and the ends are each channel's lowest and highest level, Red 60 / 156,
/// Green 50 / 150 and Blue 30 / 150, or 30 / 156 for all channels together.
#[test]
fn default_targets_keep_todays_rows() {
    let today = [
        ("Enhance Monochromatic Contrast", [(30.0, 1.0, 156.0), (0.0, 1.0, 255.0), (0.0, 1.0, 255.0), (0.0, 1.0, 255.0)]),
        ("Enhance Per Channel Contrast", [(0.0, 1.0, 255.0), (60.0, 1.0, 156.0), (50.0, 1.0, 150.0), (30.0, 1.0, 150.0)]),
    ];
    for (algorithm, wanted) in today {
        let (mut h, id) = options_dialog("rgb", issue_document);
        choose(&mut h, algorithm);
        ok(&mut h);
        let plain = rows(&h, id);
        assert_eq!(plain, wanted, "{algorithm}: today's rows");
        let (mut h, id) = options_dialog("rgb", issue_document);
        choose(&mut h, algorithm);
        set(&mut h, "targetShadows", json!("#000000")).unwrap();
        set(&mut h, "targetHighlights", json!([255, 255, 255])).unwrap();
        ok(&mut h);
        assert_eq!(rows(&h, id), plain, "{algorithm}");
    }
    let (mut h, id) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Monochromatic Contrast");
    set(&mut h, "targetShadows", json!([20, 30, 40])).unwrap();
    ok(&mut h);
    let got = rows(&h, id);
    assert_eq!(got[0], (0.0, 1.0, 255.0), "coloured targets leave the composite: {got:?}");
    assert!(got[1].0 != got[3].0 && got[1].2 == got[3].2, "each channel has its own black, the same white: {got:?}");
}

/// The picker's OK and the options' OK with no pass between them (an agent's two requests in a row): Auto runs with the
/// picked target, as it does with the target set in the dialog.
#[test]
fn an_ok_right_after_the_pickers_ok_runs_with_the_picked_target() {
    let (mut h, id) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Per Channel Contrast");
    set(&mut h, "targetShadows", json!([20, 40, 60])).unwrap();
    ok(&mut h);
    let wanted = rows(&h, id);

    let (mut h, id) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Per Channel Contrast");
    h.get_by_role_and_label(Role::ColorWell, "Shadows").click();
    h.run_steps(4);
    let picker = crate::color_picker_ui::top(h.state()).expect("Shadows opens the colour picker");
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#14283c");
    let options = h.state().framework.dialogs.get::<AutoOptionsDialog>().map(|d| d.id()).expect("the options dialog");
    dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    dialogs::testing::confirm(h.state_mut(), options).unwrap();
    h.run_steps(6);
    let got = rows(&h, id);
    assert_eq!(got, wanted, "the picked Shadows target is used");
    assert!(got[1].0 != 60.0, "the target moved the Red black: {got:?}");
}

/// The picker's OK, then a target set directly before a dialog pass (an agent's two requests in a row): the target set
/// last stays. The picker's answer was written at its OK and is not written again on the next pass.
#[test]
fn a_target_set_after_the_pickers_ok_is_not_overwritten_by_it() {
    let (mut h, _) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Per Channel Contrast");
    h.get_by_role_and_label(Role::ColorWell, "Shadows").click();
    h.run_steps(4);
    let picker = crate::color_picker_ui::top(h.state()).expect("Shadows opens the colour picker");
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#14283c");
    dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    set(&mut h, "targetShadows", json!([1, 2, 3])).unwrap();
    assert_eq!(fields(&h)["targetShadows"], json!([1, 2, 3]), "the target set last stays");
}

/// The Midtones target is kept but has no effect yet: the dialog says so, and Auto gives the same rows.
#[test]
fn a_midtone_target_says_it_has_no_effect() {
    let (mut h, id) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Per Channel Contrast");
    assert!(h.query_by_label("The Midtones target has no effect yet.").is_none());
    set(&mut h, "targetMidtones", json!([100, 120, 140])).unwrap();
    assert!(h.query_by_label("The Midtones target has no effect yet.").is_some());
    ok(&mut h);
    let with_midtone = rows(&h, id);
    let (mut h, id) = options_dialog("rgb", issue_document);
    choose(&mut h, "Enhance Per Channel Contrast");
    ok(&mut h);
    assert_eq!(rows(&h, id), with_midtone);
}

/// A malformed colour, and a target with Enhance Brightness and Contrast, are refused over the control channel.
#[test]
fn malformed_targets_are_refused() {
    let (mut h, _) = options_dialog("rgb", issue_document);
    assert!(set(&mut h, "targetShadows", json!([20, 30, 40])).is_err(), "greyed with Enhance Brightness and Contrast");
    choose(&mut h, "Enhance Per Channel Contrast");
    for bad in [json!([1, 2]), json!([0, 0, 256]), json!([0.5, 0, 0]), json!("#12345"), json!("red"), json!(null)] {
        assert!(set(&mut h, "targetHighlights", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(fields(&h)["targetHighlights"], json!([255, 255, 255]));
}

/// Grayscale and Lab documents show the Shadows and Highlights swatches only.
#[test]
fn grayscale_and_lab_have_two_swatches() {
    for mode in ["grayscale", "lab"] {
        let (h, _) = options_dialog(mode, |_| {});
        assert!(h.query_by_role_and_label(Role::ColorWell, "Shadows").is_some(), "{mode}");
        assert!(h.query_by_role_and_label(Role::ColorWell, "Highlights").is_some(), "{mode}");
        assert!(h.query_by_role_and_label(Role::ColorWell, "Midtones").is_none(), "{mode}");
    }
    let (h, _) = options_dialog("rgb", |_| {});
    assert!(h.query_by_role_and_label(Role::ColorWell, "Midtones").is_some());
}
