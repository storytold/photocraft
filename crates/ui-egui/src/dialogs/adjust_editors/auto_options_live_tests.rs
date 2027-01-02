//! #28031: Auto Color Correction Options over the Levels dialog runs Auto as soon as it opens and again on each change,
//! so the Levels rows and the canvas preview follow it while it stays open; OK keeps the last result, and Cancel and
//! Esc put back the rows from before it opened. None of it is a history state: the Levels dialog's OK makes the one.
//! The app is driven through its dialog host with real clicks and keys; the expected rows come from how the test
//! document is built (its darkest and brightest strips), not from the analysis.

use craft::imaging::ui::adjust::Levels;
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::adjust_editors::AdjustValue;
use crate::dialogs::auto_color_options::{AutoOptions, AutoOptionsDialog, DEFAULTS, levels_auto};
use crate::{PhotocraftApp, adjust_dialog, dialogs};

type H = Harness<'static, Box<PhotocraftApp>>;

const OPTIONS: &str = "Options…";
const MONOCHROMATIC: &str = "Enhance Monochromatic Contrast";
const PER_CHANNEL: &str = "Enhance Per Channel Contrast";
const IDENTITY: (f64, f64, f64) = (0.0, 1.0, 255.0);
/// Enhance Monochromatic Contrast on the test document: the composite to the ends of all three channels together.
const MONOCHROMATIC_ROWS: [(f64, f64, f64); 4] = [(30.0, 1.0, 114.0), IDENTITY, IDENTITY, IDENTITY];
/// Enhance Per Channel Contrast on the test document: each channel to its own ends, the composite back to identity.
const PER_CHANNEL_ROWS: [(f64, f64, f64); 4] = [IDENTITY, (40.0, 1.0, 104.0), (50.0, 1.0, 114.0), (30.0, 1.0, 78.0)];

/// The Levels dialog over a 340 x 120 RGB document of 17 strips 20 px wide, strip i = (40+4i, 50+4i, 30+3i): red
/// spans 40..=104, green 50..=114 and blue 30..=78; all three together 30..=114. `saved` is the options' saved
/// defaults, if any.
fn levels_dialog(saved: Option<serde_json::Value>) -> (H, DialogId) {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 340, "height": 120, "mode": "rgb", "depth": 8})).unwrap();
    for i in 0..17u8 {
        let (r, g, b) = (40 + 4 * i, 50 + 4 * i, 30 + 3 * i);
        session.execute("select.rect", json!({"x": 20 * i32::from(i), "y": 0, "width": 20, "height": 120})).unwrap();
        session.execute("edit.fill", json!({"color": format!("#{r:02x}{g:02x}{b:02x}")})).unwrap();
    }
    session.execute("select.deselect", json!({})).unwrap();
    if let Some(saved) = saved {
        session.edit_prefs(|prefs| {
            prefs.dialogs.insert(DEFAULTS.into(), saved);
        });
    }
    dialog_over(session)
}

/// The Levels dialog over `session`'s active document.
fn dialog_over(session: photocraft_engine::Session) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = adjust_dialog::open(h.state_mut(), "image.adjustments.levels").unwrap();
    h.run_steps(5);
    (h, id)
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

/// Sets a field of the options dialog as automation does, then lets the app run a few passes.
fn set_field(h: &mut H, field: &str, value: serde_json::Value) {
    let child = h.state().framework.dialogs.stack().top().expect("the options dialog is on top");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, child, field, value).unwrap();
    h.run_steps(4);
}

fn levels(h: &H, id: DialogId) -> Vec<Levels> {
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).expect("the Levels dialog is open").value().value else {
        panic!("a Levels value")
    };
    levels.clone()
}

/// The dialog's rows as (input black, gamma, input white): the composite, then red, green and blue.
fn rows(h: &H, id: DialogId) -> Vec<(f64, f64, f64)> {
    levels(h, id).iter().map(|row| (row.in_black, row.gamma, row.in_white)).collect()
}

/// The canvas preview's key: it changes whenever the preview shows other settings.
fn preview_key(h: &mut H) -> u64 {
    crate::adjust_preview::display_doc(h.state_mut(), 0).expect("the Levels dialog previews on the canvas").1
}

/// The document's revision and its number of history states.
fn history(h: &H) -> (u64, usize) {
    let st = h.state().session.active().unwrap();
    (st.revision, st.history.past_len())
}

/// Hand-set rows on every channel, none of them the defaults: what Cancel must give back exactly.
fn hand_set(h: &mut H, id: DialogId) -> Vec<Levels> {
    if let AdjustValue::Levels { levels } = &mut adjust_dialog::hosted_mut(h.state_mut(), id).value_mut().value {
        for (i, row) in levels.iter_mut().enumerate() {
            let i = i as f64;
            (row.in_black, row.gamma, row.in_white, row.out_black, row.out_white) = (12.0 + i, 1.3 + i / 10.0, 230.0 - i, 5.0 + i, 250.0 - i);
        }
    }
    h.run_steps(3);
    levels(h, id)
}

#[test]
fn opening_the_dialog_runs_auto_at_once() {
    // With the saved algorithm: no click in the dialog.
    let (mut h, id) = levels_dialog(Some(json!({"algorithm": "monochromatic", "clipShadows": 0.1, "clipHighlights": 0.1})));
    assert_eq!(rows(&h, id), [IDENTITY; 4]);
    let key = preview_key(&mut h);
    open_options(&mut h);
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS, "the Levels rows follow the opening");
    assert_ne!(preview_key(&mut h), key, "and so does the canvas preview");

    // With the default algorithm, Enhance Brightness and Contrast: the result its analysis gives over what the
    // dialog showed.
    let (mut h, id) = levels_dialog(None);
    let before = levels(&h, id);
    open_options(&mut h);
    let setup = super::levels_setup(h.state(), id).expect("the Levels dialog's setup");
    let expected = levels_auto(&setup, &AutoOptions::default(), &before).unwrap();
    assert_ne!(expected, before, "the test document leaves room for a correction");
    assert_eq!(levels(&h, id), expected);
}

#[test]
fn each_change_runs_auto_again_and_ok_keeps_the_last_result() {
    let (mut h, id) = levels_dialog(None);
    let (revision, states) = history(&h);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    assert!(options_open(&h), "the dialog stays open");
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS);
    let key = preview_key(&mut h);

    pick(&mut h, PER_CHANNEL);
    assert_eq!(rows(&h, id), PER_CHANNEL_ROWS, "each channel by itself, and no longer the composite");
    let per_channel = preview_key(&mut h);
    assert_ne!(per_channel, key, "the canvas preview follows the algorithm");

    // A clip that leaves out the darkest strip (1/17 of the samples) and part of the next: each black end moves to
    // the second strip's level.
    set_field(&mut h, "clipShadows", json!(9.99));
    assert_eq!(rows(&h, id), [IDENTITY, (44.0, 1.0, 104.0), (54.0, 1.0, 114.0), (33.0, 1.0, 78.0)], "the clip value runs Auto again");
    assert_ne!(preview_key(&mut h), per_channel, "the canvas preview follows the clip value");
    // Save as defaults changes no result: nothing runs again.
    let shown = levels(&h, id);
    set_field(&mut h, "saveAsDefaults", json!(true));
    assert_eq!(levels(&h, id), shown);

    assert_eq!(history(&h), (revision, states), "no history state while the dialog previews");
    press(&mut h, Key::Enter);
    assert!(!options_open(&h), "Enter is OK");
    assert_eq!(rows(&h, id), [IDENTITY, (44.0, 1.0, 104.0), (54.0, 1.0, 114.0), (33.0, 1.0, 78.0)], "OK keeps the last result");
    assert_eq!(history(&h), (revision, states), "the options dialog's OK is no history state either");

    // The Levels dialog's OK makes the one state.
    press(&mut h, Key::Enter);
    assert!(adjust_dialog::hosted(h.state(), id).is_none(), "Enter is the Levels dialog's OK");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), states + 1, "one history state");
}

#[test]
fn cancel_and_esc_restore_exactly_the_rows_from_before() {
    for close in ["Esc", "Cancel"] {
        let (mut h, id) = levels_dialog(None);
        let before = hand_set(&mut h, id);
        let (revision, states) = history(&h);
        let key = preview_key(&mut h);
        open_options(&mut h);
        pick(&mut h, PER_CHANNEL);
        assert_ne!(levels(&h, id), before, "{close}: the dialog previews its result");
        if close == "Esc" {
            press(&mut h, Key::Escape);
        } else {
            // The options dialog's Cancel is the one drawn over the Levels dialog's.
            let cancel = h.query_all_by_role_and_label(Role::Button, "Cancel").last().expect("a Cancel button").rect().center();
            click(&mut h, cancel);
        }
        assert!(!options_open(&h), "{close} closes the options dialog");
        assert!(adjust_dialog::hosted(h.state(), id).is_some(), "{close}: the Levels dialog stays open");
        assert_eq!(levels(&h, id), before, "{close} puts back every channel's rows, outputs included");
        assert_eq!(preview_key(&mut h), key, "{close}: the canvas preview shows the rows from before");
        assert_eq!(history(&h), (revision, states), "{close}: no history state");

        // Opened again, Cancel goes back to the same rows, not to the first opening's result.
        open_options(&mut h);
        pick(&mut h, MONOCHROMATIC);
        press(&mut h, Key::Escape);
        assert_eq!(levels(&h, id), before, "{close}: a second Cancel gives back the same rows");
    }
}

#[test]
fn cancel_after_an_ok_goes_back_to_that_ok_result() {
    let (mut h, id) = levels_dialog(None);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    press(&mut h, Key::Enter);
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS);
    open_options(&mut h);
    pick(&mut h, PER_CHANNEL);
    assert_eq!(rows(&h, id), PER_CHANNEL_ROWS);
    press(&mut h, Key::Escape);
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS, "Cancel restores what the dialog showed when it opened the second time");
}

#[test]
fn a_dialog_where_no_algorithm_can_run_changes_nothing_and_reports_nothing() {
    // A new, empty layer: nothing to measure, so nothing runs live and no error shows.
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 40, "height": 30, "mode": "rgb", "depth": 8})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    let (mut h, id) = dialog_over(session);
    let before = levels(&h, id);
    open_options(&mut h);
    assert_eq!(levels(&h, id), before);
    assert!(!h.state().ui.status_error, "no error for an Auto nobody asked for: {}", h.state().ui.status);
    press(&mut h, Key::Escape);
    assert_eq!(levels(&h, id), before);
}

#[test]
fn cancel_after_a_conversion_under_the_dialog_keeps_the_rows_of_the_new_mode() {
    // The control channel converts the document to Grayscale while the options dialog is open: the Levels dialog
    // follows with the one gray row, and Cancel must not put the four RGB rows from before back into it.
    let (mut h, id) = levels_dialog(None);
    hand_set(&mut h, id);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    h.state_mut().session.execute("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(3);
    let reseeded = levels(&h, id);
    assert_eq!(reseeded.len(), 1, "the dialog follows the conversion");
    press(&mut h, Key::Escape);
    assert!(!options_open(&h), "Esc closes the options dialog");
    assert_eq!(levels(&h, id), reseeded, "no RGB row comes back after the conversion");
}

/// A change made while the Levels dialog's target is gone reports nothing, on this pass or the next ones. It runs once
/// the target is back, so the rows then match the options the dialog shows instead of staying at the run before the
/// change. OK with the target gone still says why it can't run.
#[test]
fn a_change_while_the_target_is_gone_runs_once_it_is_back() {
    let (mut h, id) = levels_dialog(None);
    let layer = h.state().session.active().and_then(|st| st.active_layer).expect("a layer").0;
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": 987_654}));
    h.state_mut().ui.status = "before".into();
    pick(&mut h, PER_CHANNEL);
    h.run_steps(4);
    assert_eq!(h.state().ui.status, "before", "a live change with the target gone reports nothing");
    assert!(!h.state().ui.status_error);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": layer}));
    h.run_steps(4);
    assert_eq!(rows(&h, id), PER_CHANNEL_ROWS, "the change runs once the target is back");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
}

/// The rows of a run are replaced when automation retargets the dialog: the same options, picked again after the target
/// came back, must run again instead of being taken for done.
#[test]
fn the_options_run_again_when_a_retarget_replaced_their_rows() {
    let (mut h, id) = levels_dialog(None);
    let layer = h.state().session.active().and_then(|st| st.active_layer).expect("a layer").0;
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": 987_654}));
    h.run_steps(4);
    assert_ne!(rows(&h, id), MONOCHROMATIC_ROWS, "the retarget replaced the rows Auto wrote");
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": layer}));
    h.run_steps(4);
    assert_eq!(rows(&h, id), MONOCHROMATIC_ROWS, "the options still shown ran again over the restored target");
}

/// A conversion and back, with the options dialog open, seeds the rows twice; Cancel puts back the rows of the last seed,
/// not what the live runs wrote since.
#[test]
fn cancel_after_a_round_trip_through_gray_puts_back_the_rows_seeded_for_rgb() {
    let (mut h, id) = levels_dialog(None);
    let opened_with = hand_set(&mut h, id);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    h.state_mut().session.execute("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(levels(&h, id).len(), 1, "the dialog follows the conversion");
    h.state_mut().session.execute("image.mode.rgb", json!({})).unwrap();
    h.run_steps(3);
    pick(&mut h, PER_CHANNEL);
    assert_ne!(rows(&h, id), [IDENTITY; 4], "a live run wrote rows for the RGB document");
    press(&mut h, Key::Escape);
    assert!(!options_open(&h));
    assert_eq!(rows(&h, id), [IDENTITY; 4], "Cancel puts back the rows seeded for RGB");
    assert_ne!(levels(&h, id), opened_with, "not the rows the dialog had before the conversion");
}

/// Rows set together with the address of the same target stay: the options are not run again over them.
#[test]
fn rows_set_with_the_address_of_the_same_target_stay() {
    let (mut h, id) = levels_dialog(None);
    let layer = h.state().session.active().and_then(|st| st.active_layer).expect("a layer").0;
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    assert!(adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": layer, "inBlack": 77})));
    h.run_steps(4);
    assert_eq!(rows(&h, id)[0].0, 77.0, "Auto did not run over the rows that were set");
}

/// A retarget under the open options dialog replaces the rows; Cancel puts back the rows it left, not those of the
/// target before.
#[test]
fn cancel_after_a_retarget_puts_back_the_rows_the_retarget_left() {
    let (mut h, id) = levels_dialog(None);
    let layer = h.state().session.active().and_then(|st| st.active_layer).expect("a layer").0;
    let before = hand_set(&mut h, id);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": 987_654}));
    h.run_steps(4);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": layer}));
    h.run_steps(4);
    press(&mut h, Key::Escape);
    assert!(!options_open(&h));
    assert_eq!(rows(&h, id), [IDENTITY; 4], "Cancel puts back the rows the retarget left");
    assert_ne!(levels(&h, id), before, "not the rows from before the retarget");
}

/// OK of the options dialog with the Levels dialog's target gone reports it, as before.
#[test]
fn ok_with_the_target_gone_reports_it() {
    let (mut h, id) = levels_dialog(None);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"layer": 987_654}));
    pick(&mut h, PER_CHANNEL);
    press(&mut h, Key::Enter);
    assert!(h.state().ui.status_error && h.state().ui.status.contains("missing or unavailable"), "{}", h.state().ui.status);
}

/// After a conversion to Grayscale under the dialog no algorithm can run: a change in the dialog runs nothing and
/// reports nothing. OK still says why it can't run.
#[test]
fn a_change_after_a_conversion_to_gray_runs_nothing_and_reports_nothing() {
    let (mut h, id) = levels_dialog(None);
    open_options(&mut h);
    pick(&mut h, MONOCHROMATIC);
    h.state_mut().session.execute("image.mode.grayscale", json!({})).unwrap();
    h.run_steps(4);
    let before = rows(&h, id);
    pick(&mut h, PER_CHANNEL);
    assert!(!h.state().ui.status_error, "a live change reports nothing: {}", h.state().ui.status);
    assert_eq!(rows(&h, id), before, "and changes no row");
    press(&mut h, Key::Enter);
    assert!(h.state().ui.status_error, "OK reports the algorithm that cannot run");
}
