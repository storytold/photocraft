//! #28047: Auto Color Correction Options › Save as defaults. The saved algorithm and Clip values are the preference
//! `autoColorOptions`: the options dialog opens with them, and the Levels dialog's Auto runs with them, also after the
//! Levels dialog that saved them was cancelled. OK without the box, Cancel and Esc save nothing.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::adjust_editors::AdjustValue;
use crate::dialogs::auto_color_options::{AutoOptionsDialog, DEFAULTS};
use crate::{PhotocraftApp, adjust_dialog, dialogs};
use photocraft_engine::prefs::{AutoAlgorithm, AutoColorOptions};

type H = Harness<'static, Box<PhotocraftApp>>;

const LEVELS: &str = "image.adjustments.levels";
const MONOCHROMATIC: &str = "Enhance Monochromatic Contrast";
const PER_CHANNEL: &str = "Enhance Per Channel Contrast";
const BRIGHTNESS_CONTRAST: &str = "Enhance Brightness and Contrast";
const SAVE: &str = "Save as defaults";
const IDENTITY: (f64, f64, f64) = (0.0, 1.0, 255.0);
/// Enhance Per Channel Contrast on [`low_contrast`] at 0.10 %: each channel to its own ends.
const PER_CHANNEL_ROWS: [(f64, f64, f64); 4] = [IDENTITY, (40.0, 1.0, 104.0), (50.0, 1.0, 114.0), (30.0, 1.0, 78.0)];

/// A low-contrast document whose channels end at different levels: 17 strips, strip i = (40+4i, 50+4i, 30+3i). Red
/// spans 40..=104, green 50..=114 and blue 30..=78.
fn low_contrast(depth: u32) -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 340, "height": 120, "mode": "rgb", "depth": depth})).unwrap();
    for i in 0..17u8 {
        let [r, g, b] = [40 + 4 * i, 50 + 4 * i, 30 + 3 * i];
        session.execute("select.rect", json!({"x": 20 * i32::from(i), "y": 0, "width": 20, "height": 120})).unwrap();
        session.execute("edit.fill", json!({"color": format!("#{r:02x}{g:02x}{b:02x}")})).unwrap();
    }
    session.execute("select.deselect", json!({})).unwrap();
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn open_levels(h: &mut H) -> DialogId {
    let id = adjust_dialog::open(h.state_mut(), LEVELS).unwrap();
    h.run_steps(5);
    id
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(4);
}

fn click_label(h: &mut H, role: Role, label: &str) {
    let at = h.get_by_role_and_label(role, label).rect().center();
    click(h, at);
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run_steps(4);
}

fn options_open(h: &H) -> bool {
    h.state().framework.dialogs.is_open::<AutoOptionsDialog>()
}

fn open_options(h: &mut H) {
    click_label(h, Role::Button, "Options…");
    assert!(options_open(h), "Options… opens the Auto Color Correction Options dialog");
}

fn chosen(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

fn rows(h: &H, id: DialogId) -> Vec<(f64, f64, f64)> {
    let AdjustValue::Levels { levels } = &adjust_dialog::hosted(h.state(), id).expect("the Levels dialog is open").value().value else {
        panic!("a Levels value")
    };
    levels.iter().map(|row| (row.in_black, row.gamma, row.in_white)).collect()
}

fn saved(h: &H) -> AutoColorOptions {
    h.state().session.prefs().auto_color_options
}

fn per_channel_saved() -> AutoColorOptions {
    AutoColorOptions { algorithm: AutoAlgorithm::PerChannel, ..AutoColorOptions::default() }
}

#[test]
fn levels_auto_and_the_options_start_with_the_saved_defaults_after_levels_was_cancelled() {
    for depth in [8, 16] {
        let mut h = low_contrast(depth);
        let levels = open_levels(&mut h);
        open_options(&mut h);
        click_label(&mut h, Role::RadioButton, PER_CHANNEL);
        click_label(&mut h, Role::CheckBox, SAVE);
        press(&mut h, Key::Enter);
        assert!(!options_open(&h), "{depth} bit: Enter is OK");
        assert_eq!(saved(&h), per_channel_saved(), "{depth} bit: OK with the box saves");
        // Cancelling the Levels dialog keeps the defaults.
        press(&mut h, Key::Escape);
        assert!(adjust_dialog::hosted(h.state(), levels).is_none(), "{depth} bit: Esc cancels Levels");
        assert_eq!(saved(&h), per_channel_saved(), "{depth} bit: cancelling Levels keeps them");

        let next = open_levels(&mut h);
        click_label(&mut h, Role::Button, "Auto");
        assert_eq!(rows(&h, next), PER_CHANNEL_ROWS, "{depth} bit: the next Levels › Auto runs Enhance Per Channel Contrast");
        open_options(&mut h);
        assert!(chosen(&h, PER_CHANNEL), "{depth} bit: the options open on the saved algorithm");
        assert_eq!(h.get_by_role_and_label(Role::CheckBox, SAVE).accesskit_node().toggled(), Some(Toggled::False), "{depth} bit: the box is off");
    }
}

#[test]
fn ok_without_the_box_leaves_the_next_levels_on_the_previous_defaults() {
    let mut h = low_contrast(8);
    h.state_mut().session.execute("prefs.set", json!({"path": "autoColorOptions.algorithm", "value": "perChannel"})).unwrap();
    let levels = open_levels(&mut h);
    open_options(&mut h);
    assert!(chosen(&h, PER_CHANNEL), "a default set through prefs.set opens the dialog");
    click_label(&mut h, Role::RadioButton, MONOCHROMATIC);
    press(&mut h, Key::Enter);
    assert_eq!(rows(&h, levels), [(30.0, 1.0, 114.0), IDENTITY, IDENTITY, IDENTITY], "this Levels ran the chosen algorithm");
    assert_eq!(saved(&h), per_channel_saved(), "OK without the box saves nothing");
    press(&mut h, Key::Escape);

    let next = open_levels(&mut h);
    open_options(&mut h);
    assert!(chosen(&h, PER_CHANNEL), "the next Levels starts with the previous defaults");
    press(&mut h, Key::Escape);
    click_label(&mut h, Role::Button, "Auto");
    assert_eq!(rows(&h, next), PER_CHANNEL_ROWS);
}

#[test]
fn cancel_and_esc_save_nothing_also_with_the_box_on() {
    let mut h = low_contrast(8);
    open_levels(&mut h);
    for close in ["Esc", "Cancel"] {
        open_options(&mut h);
        click_label(&mut h, Role::RadioButton, PER_CHANNEL);
        click_label(&mut h, Role::CheckBox, SAVE);
        if close == "Esc" {
            press(&mut h, Key::Escape);
        } else {
            // The options dialog's Cancel is the one drawn over the Levels dialog's.
            let cancel = h.query_all_by_role_and_label(Role::Button, "Cancel").last().expect("a Cancel button").rect().center();
            click(&mut h, cancel);
        }
        assert!(!options_open(&h), "{close} closes the options");
        assert_eq!(saved(&h), AutoColorOptions::default(), "{close} saves nothing");
    }
}

#[test]
fn with_the_default_algorithm_saved_auto_keeps_the_buttons_result() {
    // Pins unchanged behaviour: Enhance Brightness and Contrast is what the button runs, so saving it (with clips it
    // does not use) changes nothing.
    let auto_rows = |save: bool| {
        let mut h = low_contrast(8);
        if save {
            h.state_mut().session.execute("prefs.set", json!({"path": "autoColorOptions", "value": {"clipShadows": 4.0, "clipHighlights": 2.0}})).unwrap();
        }
        let id = open_levels(&mut h);
        click_label(&mut h, Role::Button, "Auto");
        rows(&h, id)
    };
    assert_eq!(auto_rows(true), auto_rows(false));
}

#[test]
fn defaults_an_earlier_version_kept_as_a_dialog_memory_become_the_preference() {
    let mut h = low_contrast(8);
    {
        let app = h.state_mut();
        app.session.edit_prefs(|p| {
            p.dialogs.insert(DEFAULTS.into(), json!({"algorithm": "monochromatic", "clipShadows": 0.5, "clipHighlights": 2.25}));
        });
        app.framework.move_memories(&mut app.session);
        assert!(!app.session.prefs().dialogs.contains_key(DEFAULTS), "the old entry goes");
    }
    assert_eq!(saved(&h), AutoColorOptions { algorithm: AutoAlgorithm::Monochromatic, clip_shadows: 0.5, clip_highlights: 2.25 });
    open_levels(&mut h);
    open_options(&mut h);
    assert!(chosen(&h, MONOCHROMATIC) && !chosen(&h, BRIGHTNESS_CONTRAST));

    // An old entry that does not read leaves the delivered defaults.
    let mut h = low_contrast(8);
    let app = h.state_mut();
    app.session.edit_prefs(|p| {
        p.dialogs.insert(DEFAULTS.into(), json!("perChannel"));
    });
    app.framework.move_memories(&mut app.session);
    assert!(!app.session.prefs().dialogs.contains_key(DEFAULTS));
    assert_eq!(saved(&h), AutoColorOptions::default());
}
