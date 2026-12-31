//! #25743: the Levels dialog's Options… button and the Auto Color Correction Options dialog it opens. The app is
//! driven through its dialog host with real clicks and keys; the expected Levels rows come from how the test
//! documents are built (their darkest and brightest strips), not from the analysis.

use craft::imaging::ui::adjust::Levels;
use craft::ui::dialog::{DialogId, StackDialog as _};
use egui::accesskit::{Role, Toggled};
use egui::{Key, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::adjust_editors::AdjustValue;
use crate::dialogs::auto_color_options::{AutoAlgorithm, AutoOptions, AutoOptionsDialog, levels_auto};
use crate::{PhotocraftApp, adjust_dialog, dialogs};

type H = Harness<'static, Box<PhotocraftApp>>;

const OPTIONS: &str = "Options…";
const MONOCHROMATIC: &str = "Enhance Monochromatic Contrast";
const PER_CHANNEL: &str = "Enhance Per Channel Contrast";
const DARK_LIGHT: &str = "Find Dark & Light Colors";
const BRIGHTNESS_CONTRAST: &str = "Enhance Brightness and Contrast";

/// The Levels dialog over a `mode` document of `depth` bits filled by `paint`.
fn levels_dialog(mode: &str, depth: u32, paint: impl FnOnce(&mut photocraft_engine::Session)) -> (H, DialogId) {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 340, "height": 120, "mode": mode, "depth": depth})).unwrap();
    paint(&mut session);
    // A paint that selected nothing has nothing to deselect.
    let _ = session.execute("select.deselect", json!({}));
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = adjust_dialog::open(h.state_mut(), "image.adjustments.levels").unwrap();
    h.run_steps(5);
    (h, id)
}

fn strip(session: &mut photocraft_engine::Session, x: i32, y: i32, [r, g, b]: [u8; 3]) {
    session.execute("select.rect", json!({"x": x, "y": y, "width": 20, "height": 60})).unwrap();
    session.execute("edit.fill", json!({"color": format!("#{r:02x}{g:02x}{b:02x}")})).unwrap();
}

/// The full-range document #25743 measured: 17 gray strips 0, 16, …, 240, 255 over colour strips, the rest white.
fn full_range(session: &mut photocraft_engine::Session) {
    for i in 0..17u8 {
        let gray = if i == 16 { 255 } else { 16 * i };
        strip(session, 20 * i32::from(i), 0, [gray; 3]);
    }
    for (i, colour) in [[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0], [30, 60, 90], [128, 128, 128]].into_iter().enumerate() {
        strip(session, 20 * i as i32, 60, colour);
    }
}

/// A low-contrast document whose channels end at different levels: 17 strips, strip i = (40+4i, 50+4i, 30+3i),
/// over both halves. Red spans 40..=104, green 50..=114 and blue 30..=78; all three together 30..=114.
fn low_contrast(session: &mut photocraft_engine::Session) {
    for i in 0..17u8 {
        for y in [0, 60] {
            strip(session, 20 * i32::from(i), y, [40 + 4 * i, 50 + 4 * i, 30 + 3 * i]);
        }
    }
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(4);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn open_options(h: &mut H) {
    let at = h.get_by_role_and_label(Role::Button, OPTIONS).rect().center();
    click(h, at);
    assert!(options_open(h), "Options… opens the Auto Color Correction Options dialog");
}

fn options_open(h: &H) -> bool {
    h.state().framework.dialogs.is_open::<AutoOptionsDialog>()
}

fn pick(h: &mut H, algorithm: &str) {
    let at = h.get_by_role_and_label(Role::RadioButton, algorithm).rect().center();
    click(h, at);
}

/// The dialog's rows as (input black, gamma, input white): the composite, then red, green and blue.
fn rows(h: &H, id: DialogId) -> Vec<(f64, f64, f64)> {
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).expect("the Levels dialog is open").value().value else {
        panic!("a Levels value")
    };
    levels.iter().map(|row| (row.in_black, row.gamma, row.in_white)).collect()
}

/// Edits the composite row as a user's typing would leave it.
fn edit_composite(h: &mut H, id: DialogId, edit: impl FnOnce(&mut Levels)) {
    if let AdjustValue::Levels { levels } = &mut adjust_dialog::hosted_mut(h.state_mut(), id).value_mut().value {
        edit(&mut levels[0]);
    }
    h.run_steps(3);
}

fn enabled(h: &H, role: Role, label: &str) -> bool {
    !h.get_by_role_and_label(role, label).accesskit_node().is_disabled()
}

const IDENTITY: (f64, f64, f64) = (0.0, 1.0, 255.0);

#[test]
fn options_follows_auto_and_opens_the_dialog_with_the_reference_controls() {
    let (mut h, _) = levels_dialog("rgb", 8, full_range);
    let auto = h.get_by_role_and_label(Role::Button, "Auto").rect();
    let options = h.get_by_role_and_label(Role::Button, OPTIONS).rect();
    assert!(options.left() >= auto.right() || options.top() >= auto.bottom(), "Options… {options:?} comes directly after Auto {auto:?}");
    open_options(&mut h);

    // The algorithms, top to bottom, with the default one chosen.
    let algorithms = [MONOCHROMATIC, PER_CHANNEL, DARK_LIGHT, BRIGHTNESS_CONTRAST];
    let tops: Vec<f32> = algorithms.iter().map(|label| h.get_by_role_and_label(Role::RadioButton, label).rect().top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the algorithms stand in the reference order: {tops:?}");
    let chosen = |h: &H, label: &str| h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True);
    assert!(chosen(&h, BRIGHTNESS_CONTRAST), "Enhance Brightness and Contrast is the default");

    // Below them Snap Neutral Midtones, the target colours with their Clip values, and Save as defaults.
    let top = |h: &H, role: Role, label: &str| h.get_by_role_and_label(role, label).rect().top();
    let snap = top(&h, Role::CheckBox, "Snap Neutral Midtones");
    let (shadows, highlights) = (top(&h, Role::SpinButton, "Clip shadows"), top(&h, Role::SpinButton, "Clip highlights"));
    let save = top(&h, Role::CheckBox, "Save as defaults");
    assert!(tops[3] < snap && snap < shadows && shadows < highlights && highlights < save, "{snap} {shadows} {highlights} {save}");
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Save as defaults").accesskit_node().toggled(), Some(Toggled::False));
    for clip in ["Clip shadows", "Clip highlights"] {
        let node = h.get_by_role_and_label(Role::SpinButton, clip);
        assert_eq!(node.accesskit_node().numeric_value(), Some(0.1), "{clip} opens at 0.10 %");
    }

    // With the default algorithm the clipping is greyed; another algorithm enables it.
    assert!(!enabled(&h, Role::SpinButton, "Clip shadows") && !enabled(&h, Role::SpinButton, "Clip highlights"));
    assert!(!enabled(&h, Role::CheckBox, "Snap Neutral Midtones"));
    pick(&mut h, MONOCHROMATIC);
    assert!(chosen(&h, MONOCHROMATIC) && !chosen(&h, BRIGHTNESS_CONTRAST));
    assert!(enabled(&h, Role::SpinButton, "Clip shadows") && enabled(&h, Role::SpinButton, "Clip highlights"));
}

#[test]
fn ok_runs_auto_again_with_the_chosen_algorithm() {
    // The measured case: Enhance Monochromatic Contrast on the full-range document gives 0 / 1.00 / 255.
    let (mut h, id) = levels_dialog("rgb", 8, full_range);
    edit_composite(&mut h, id, |row| (row.in_black, row.gamma, row.in_white) = (20.0, 1.5, 200.0));
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    press(&mut h, Key::Enter);
    assert!(!options_open(&h), "Enter is OK");
    assert_eq!(rows(&h, id), [IDENTITY; 4], "the full-range document needs no correction");

    // Where the image leaves room, each algorithm moves its own rows to the image's ends.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    edit_composite(&mut h, id, |row| row.out_black = 10.0);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    press(&mut h, Key::Enter);
    assert_eq!(rows(&h, id), [(30.0, 1.0, 114.0), IDENTITY, IDENTITY, IDENTITY], "all channels alike, by the three together");

    open_options(&mut h);
    pick(&mut h, PER_CHANNEL);
    // The options dialog's OK is the one drawn over the Levels dialog's.
    let ok = h.query_all_by_role_and_label(Role::Button, "OK").last().expect("an OK button").rect().center();
    click(&mut h, ok);
    assert_eq!(rows(&h, id), [IDENTITY, (40.0, 1.0, 104.0), (50.0, 1.0, 114.0), (30.0, 1.0, 78.0)], "each channel by itself, and no longer the composite");
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).unwrap().value().value else { panic!("a Levels value") };
    assert_eq!(levels[0].out_black, 10.0, "Auto leaves the outputs alone");
}

#[test]
fn cancel_leaves_the_levels_values() {
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    edit_composite(&mut h, id, |row| (row.in_black, row.gamma) = (12.0, 1.3));
    let before = rows(&h, id);
    open_options(&mut h);
    pick(&mut h, PER_CHANNEL);
    press(&mut h, Key::Escape);
    assert!(!options_open(&h), "Esc is Cancel");
    assert!(adjust_dialog::hosted(h.state(), id).is_some(), "the Levels dialog stays open");
    assert_eq!(rows(&h, id), before);
}

#[test]
fn an_algorithm_that_cannot_run_is_greyed_and_never_replaced_by_another() {
    // Find Dark & Light Colors has no measurement in the Levels dialog yet.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    assert!(!enabled(&h, Role::RadioButton, DARK_LIGHT));
    let before = rows(&h, id);
    pick(&mut h, DARK_LIGHT);
    press(&mut h, Key::Enter);
    assert_eq!(rows(&h, id)[1..], before[1..], "a click on the greyed algorithm chose nothing: the channel rows stay");
    // Automation gets the same refusal, and the analysis refuses the algorithm instead of running another.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    let child = h.state().framework.dialogs.stack().top().expect("the options dialog is on top");
    let ctx = h.ctx.clone();
    let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, child, "algorithm", json!("darkLight"));
    assert!(refused.is_err_and(|error| error.contains(DARK_LIGHT)), "automation can't choose it either");
    // Over the histograms of this document, where another algorithm runs.
    let setup = super::levels_setup(h.state(), id).expect("the Levels dialog's setup");
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).unwrap().value().value else { panic!("a Levels value") };
    let with = |algorithm| AutoOptions { algorithm, ..Default::default() };
    assert!(levels_auto(&setup, &with(AutoAlgorithm::Monochromatic), levels).is_ok(), "the setup is one Auto measures");
    assert!(levels_auto(&setup, &with(AutoAlgorithm::DarkLight), levels).is_err());

    // 16-bit documents: the default algorithm was measured at 8 bits only, so it is greyed and the dialog opens on
    // the first algorithm that runs.
    let (mut h, _) = levels_dialog("rgb", 16, low_contrast);
    open_options(&mut h);
    assert!(!enabled(&h, Role::RadioButton, BRIGHTNESS_CONTRAST));
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, MONOCHROMATIC).accesskit_node().toggled(), Some(Toggled::True));

    // A gray document has no red, green and blue to measure: nothing runs, and OK is off.
    let (mut h, id) = levels_dialog("grayscale", 8, |session| {
        session.execute("edit.fill", json!({"color": "#606060"})).unwrap();
    });
    let before = rows(&h, id);
    open_options(&mut h);
    for algorithm in [MONOCHROMATIC, PER_CHANNEL, DARK_LIGHT, BRIGHTNESS_CONTRAST] {
        assert!(!enabled(&h, Role::RadioButton, algorithm), "{algorithm} is greyed");
    }
    assert!(h.query_all_by_role_and_label(Role::Button, "OK").last().is_some_and(|ok| ok.accesskit_node().is_disabled()), "OK is off");
    press(&mut h, Key::Enter);
    assert_eq!(rows(&h, id), before);
}

#[test]
fn the_dialog_works_by_keyboard_and_names_its_controls_by_their_labels() {
    let (mut h, _) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    // Tab goes through the controls and comes back round, never leaving the dialog and never stopping.
    let focused = |h: &H| {
        h.query_all(egui_kittest::kittest::By::new().predicate(|node| node.is_focused())).next().map(|node| node.accesskit_node().label().unwrap_or_default())
    };
    let mut stops = Vec::new();
    for _ in 0..14 {
        press(&mut h, Key::Tab);
        stops.push(focused(&h).expect("Tab keeps the focus on a control"));
    }
    for wanted in ["Clip shadows", "Clip highlights", "Save as defaults", "OK", "Cancel"] {
        assert!(stops.iter().any(|stop| stop.starts_with(wanted)), "Tab reaches {wanted}: {stops:?}");
    }
    assert!(stops.iter().any(|stop| [MONOCHROMATIC, PER_CHANNEL, BRIGHTNESS_CONTRAST].contains(&stop.as_str())), "Tab reaches the algorithms: {stops:?}");
    assert!(!stops.iter().any(|stop| stop == OPTIONS || stop == "Auto"), "the focus stays inside the dialog: {stops:?}");
    assert!(stops[1..].contains(&stops[0]), "Tab wraps round: {stops:?}");
    assert!(options_open(&h));
}

#[test]
fn save_as_defaults_keeps_the_options_for_the_next_opening() {
    let (mut h, _) = levels_dialog("rgb", 8, low_contrast);
    let chosen = |h: &H, label: &str| h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True);
    // Without Save as defaults the next opening starts at the defaults again.
    open_options(&mut h);
    pick(&mut h, PER_CHANNEL);
    press(&mut h, Key::Enter);
    open_options(&mut h);
    assert!(chosen(&h, BRIGHTNESS_CONTRAST));
    // With it, the chosen algorithm is the one the dialog opens on.
    pick(&mut h, PER_CHANNEL);
    let save = h.get_by_role_and_label(Role::CheckBox, "Save as defaults").rect().center();
    click(&mut h, save);
    press(&mut h, Key::Enter);
    open_options(&mut h);
    assert!(chosen(&h, PER_CHANNEL));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Save as defaults").accesskit_node().toggled(), Some(Toggled::False), "the box itself is not kept");
}

#[test]
fn saved_defaults_outlive_a_restart() {
    let (mut h, _) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    let child = h.state().framework.dialogs.stack().top().expect("the options dialog is on top");
    let ctx = h.ctx.clone();
    for (field, value) in [("algorithm", json!("perChannel")), ("clipShadows", json!(0.5)), ("clipHighlights", json!(2.25)), ("saveAsDefaults", json!(true))] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, child, field, value).unwrap();
    }
    press(&mut h, Key::Enter);
    assert!(!options_open(&h));
    let prefs = h.state().session.prefs().clone();

    // The next start loads the preferences and runs `move_memories` before the first frame.
    let (mut restarted, _) = levels_dialog("rgb", 8, low_contrast);
    {
        let app = restarted.state_mut();
        app.session.edit_prefs(|p| *p = prefs);
        app.framework.move_memories(&mut app.session);
        assert!(app.session.prefs().dialogs.contains_key(dialogs::auto_color_options::DEFAULTS), "the entry stays in the preferences");
    }
    open_options(&mut restarted);
    let opened = restarted.state().framework.dialogs.get::<AutoOptionsDialog>().unwrap().json_fields().unwrap();
    assert_eq!(opened["algorithm"], json!("perChannel"));
    assert_eq!(opened["clipShadows"], json!(0.5));
    assert_eq!(opened["clipHighlights"], json!(2.25));
    assert_eq!(opened["saveAsDefaults"], json!(false), "the box itself is not kept");
}

fn has_label(h: &H, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn an_rgb_target_without_pixels_is_not_blamed_on_the_colour_mode() {
    // A new, empty layer of an RGB document: all the channels are there, with nothing in them to measure.
    let (mut h, _) = levels_dialog("rgb", 8, |session| {
        session.execute("layer.new.layer", json!({})).unwrap();
    });
    open_options(&mut h);
    for algorithm in [MONOCHROMATIC, PER_CHANNEL, DARK_LIGHT, BRIGHTNESS_CONTRAST] {
        assert!(!enabled(&h, Role::RadioButton, algorithm), "{algorithm} is greyed");
    }
    assert!(has_label(&h, "no pixels"), "the note names the empty target");
    assert!(!has_label(&h, "RGB image"), "and not the colour mode");
    // A gray document keeps the note about the colour mode.
    let (mut h, _) = levels_dialog("grayscale", 8, |session| {
        session.execute("edit.fill", json!({"color": "#606060"})).unwrap();
    });
    open_options(&mut h);
    assert!(has_label(&h, "RGB image"));
    assert!(!has_label(&h, "no pixels"));
}

#[test]
fn an_auto_that_runs_clears_the_error_of_one_that_could_not() {
    // The options dialog opens on the 8-bit default; a conversion under it makes that algorithm one that cannot run.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    h.state_mut().run("image.mode.bits16", json!({})).unwrap();
    h.run_steps(3);
    let before = rows(&h, id);
    press(&mut h, Key::Enter);
    assert!(h.state().ui.status_error, "the refused algorithm is reported");
    assert!(h.state().ui.status.contains(BRIGHTNESS_CONTRAST));
    assert_eq!(rows(&h, id), before);
    // The next Auto runs (the dialog opens on an algorithm the 16-bit document has) and takes the error away.
    open_options(&mut h);
    press(&mut h, Key::Enter);
    assert_ne!(rows(&h, id), before, "Auto ran");
    assert!(!h.state().ui.status_error, "the earlier error is gone");
    assert!(!h.state().ui.status.contains(BRIGHTNESS_CONTRAST));
}

#[test]
fn a_conversion_under_the_dialog_is_not_answered_from_the_old_histograms() {
    // The options dialog is open over an RGB document when the control channel converts it to Grayscale: OK in the
    // very next pass must not write the rows the RGB histograms gave.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    h.state_mut().session.execute("image.mode.grayscale", json!({})).unwrap();
    press(&mut h, Key::Enter);
    assert!(!options_open(&h), "Enter is OK");
    // The dialog follows the conversion: the one row of a gray document, untouched.
    assert_eq!(rows(&h, id), [IDENTITY], "no row comes from the histograms of before the conversion");
    assert!(h.state().ui.status_error, "the algorithm that cannot run in Grayscale is reported");

    // Opened after the conversion, the dialog offers no algorithm, as over a document that was gray from the start.
    open_options(&mut h);
    assert!(!enabled(&h, Role::RadioButton, MONOCHROMATIC), "nothing runs outside RGB");
}

/// The keys of the parameters the Levels dialog's OK would run.
fn param_keys(h: &H, id: DialogId) -> Vec<String> {
    adjust_dialog::command_params(h.state(), id).as_object().expect("the dialog's parameters").keys().cloned().collect()
}

#[test]
fn rows_measured_after_a_conversion_are_written_in_the_new_mode() {
    // A CMYK document converted to RGB under the open dialog: Auto measures red, green and blue, and OK must send
    // those rows under their own names, not under the inks the dialog opened with.
    let (mut h, id) = levels_dialog("cmyk", 8, low_contrast);
    assert!(param_keys(&h, id).iter().any(|key| key == "cyan"), "the dialog opens on the inks: {:?}", param_keys(&h, id));
    h.state_mut().session.execute("image.mode.rgb", json!({})).unwrap();
    h.run_steps(3);
    open_options(&mut h);
    pick(&mut h, PER_CHANNEL);
    press(&mut h, Key::Enter);
    let found = rows(&h, id);
    assert_eq!(found.len(), 4, "the composite, red, green and blue: {found:?}");
    assert!(found[1..].iter().all(|row| *row != IDENTITY), "each channel got its own ends: {found:?}");
    let keys = param_keys(&h, id);
    for ink in ["cyan", "magenta", "yellow", "black"] {
        assert!(!keys.iter().any(|key| key == ink), "no row is written as {ink}: {keys:?}");
    }
    for channel in ["red", "green", "blue"] {
        assert!(keys.iter().any(|key| key == channel), "the {channel} row is written as {channel}: {keys:?}");
    }
}

#[test]
fn options_asked_for_in_the_pass_of_a_conversion_open_on_the_converted_document() {
    // A gray document converted to RGB between the click on Options… and the pass that answers it: the options
    // dialog keeps what it opens with, so it must open on the RGB document.
    let mut converted_before_opening = 0;
    for passes_before in [0, 1] {
        let (mut h, _) = levels_dialog("grayscale", 8, |session| {
            session.execute("edit.fill", json!({"color": "#606060"})).unwrap();
        });
        let at = h.get_by_role_and_label(Role::Button, OPTIONS).rect().center();
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        h.run_steps(passes_before);
        // Once the dialog is open the conversion comes too late for this case: how many passes the click needs is
        // the host's business, so each count is tried and at least one must convert before the dialog opens.
        if options_open(&h) {
            continue;
        }
        converted_before_opening += 1;
        h.state_mut().session.execute("image.mode.rgb", json!({})).unwrap();
        h.run_steps(4);
        assert!(options_open(&h));
        assert!(enabled(&h, Role::RadioButton, MONOCHROMATIC), "the RGB document has channels to measure ({passes_before} passes before the conversion)");
    }
    assert!(converted_before_opening > 0, "no pass count converted the document before the options dialog opened");
}

#[test]
fn the_auto_button_clears_the_error_of_an_auto_that_could_not_run() {
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    h.state_mut().run("image.mode.bits16", json!({})).unwrap();
    h.run_steps(3);
    press(&mut h, Key::Enter);
    assert!(h.state().ui.status_error && h.state().ui.status.contains(BRIGHTNESS_CONTRAST), "the refused algorithm is reported");
    let before = rows(&h, id);
    let auto = h.get_by_role_and_label(Role::Button, "Auto").rect().center();
    click(&mut h, auto);
    assert_ne!(rows(&h, id), before, "Auto ran");
    assert!(!h.state().ui.status_error, "the earlier error is gone");
    assert!(!h.state().ui.status.contains(BRIGHTNESS_CONTRAST));
    // A message that is not Auto's stays.
    h.state_mut().ui.status = "Something else failed.".into();
    h.state_mut().ui.status_error = true;
    click(&mut h, auto);
    assert!(h.state().ui.status_error && h.state().ui.status == "Something else failed.");
}

#[test]
fn options_answered_over_a_layer_that_is_not_there_are_refused() {
    // The control channel addresses the open dialog to a layer the document does not have: the histograms the dialog
    // kept are the first layer's, and OK must not write rows from them.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": 987_654}));
    // What the dialog shows for the missing layer; the rows Auto wrote live (#28031) for the first layer are gone.
    let before = rows(&h, id);
    press(&mut h, Key::Enter);
    assert!(!options_open(&h), "Enter is OK");
    assert_eq!(rows(&h, id), before, "no row comes from the layer the dialog was on before");
    assert!(h.state().ui.status_error, "the refusal is reported");
    assert!(h.state().ui.status.contains("missing or unavailable"), "{}", h.state().ui.status);
}

#[test]
fn options_confirmed_right_after_a_depth_conversion_are_judged_by_the_new_depth() {
    // Two control requests in a row, with no pass between them: the document goes to 16 bits and the options dialog,
    // opened on the 8-bit default, is confirmed. The algorithm that has no 16-bit form must be refused.
    let (mut h, id) = levels_dialog("rgb", 8, low_contrast);
    open_options(&mut h);
    let before = rows(&h, id);
    let child = h.state().framework.dialogs.open_dialogs().into_iter().find(|open| open.parent == Some(id)).expect("the options dialog").id;
    h.state_mut().run("image.mode.bits16", json!({})).unwrap();
    let ctx = h.ctx.clone();
    dialogs::confirm(h.state_mut(), &ctx, child).unwrap();
    assert!(!options_open(&h), "the options dialog is answered");
    assert_eq!(rows(&h, id), before, "the algorithm the 16-bit document does not have writes no row");
    assert!(h.state().ui.status_error && h.state().ui.status.contains(BRIGHTNESS_CONTRAST), "the refusal is reported: {}", h.state().ui.status);
}
