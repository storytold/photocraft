//! #25957: Preferences › Performance › Memory Usage is one amount in MB with its percent, - and + buttons and a bar.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use craft::ui::patterns::preferences::SettingsDraft;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};

use super::super::{apply_window, tests as window_tests};
use super::{MEMORY_MB, MEMORY_PERCENT, forget_memory_amount, memory_usage_rows};
use crate::PhotocraftApp;

const AMOUNT: &str = "Let PhotoCraft Use:";
const LESS: &str = "Use Less Memory";
const MORE: &str = "Use More Memory";

/// The machine the reference application was measured on.
const RAM_MB: u64 = 12082;

type Rows = Harness<'static, SettingsDraft>;

/// The Memory Usage rows on a machine with `ram_mb` MB, over a draft of `percent`.
fn rows(ram_mb: Option<u64>, percent: u32) -> Rows {
    let mut draft = SettingsDraft::default();
    draft.set(MEMORY_PERCENT, &percent);
    draft.set(MEMORY_MB, &8192);
    let mut ready = false;
    let mut h = Harness::builder().with_size(egui::vec2(700.0, 500.0)).build_ui_state(
        move |ui, draft: &mut SettingsDraft| {
            if !std::mem::replace(&mut ready, true) {
                PhotocraftApp::setup_context(ui.ctx(), Default::default());
                return;
            }
            memory_usage_rows(ui, draft, ram_mb.map(|mb| mb << 20));
        },
        draft,
    );
    h.run_steps(4);
    h
}

fn amount(h: &Rows) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, AMOUNT).accesskit_node().numeric_value().expect("a number")
}

fn percent(h: &Rows) -> u32 {
    h.state().get(MEMORY_PERCENT).unwrap()
}

fn press(h: &mut Rows, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(3);
}

fn type_amount(h: &mut Rows, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, AMOUNT).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
}

/// Drags the bar's thumb past the left or right end.
fn drag_to_end(h: &mut Rows, right: bool) {
    let track = h.get_by_role_and_label(Role::Slider, AMOUNT).rect();
    let to = egui::pos2(if right { track.right() + 20.0 } else { track.left() - 20.0 }, track.center().y);
    h.hover_at(track.center());
    h.drag_at(track.center());
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    h.drop_at(to);
    h.run_steps(3);
}

fn disabled(h: &Rows, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

/// The measured numbers of the reference application's page.
#[test]
fn the_rows_show_the_machine_and_the_default_share() {
    let h = rows(Some(RAM_MB), 70);
    for line in ["Available RAM: 12082 MB", "Ideal Range: 6645-8699 MB", "MB (70%)"] {
        assert!(h.query_by_label(line).is_some(), "{line}");
    }
    assert_eq!(amount(&h), 8457.0);
}

#[test]
fn the_buttons_change_the_amount_by_one_percent_of_the_machine() {
    let mut h = rows(Some(RAM_MB), 70);
    type_amount(&mut h, "6000");
    assert_eq!((amount(&h), percent(&h)), (6000.0, 49), "the typed amount stays, its percent is stored");
    assert!(h.query_by_label("MB (49%)").is_some());
    for (button, mb) in [(MORE, 6120.0), (MORE, 6241.0), (LESS, 6120.0)] {
        press(&mut h, button);
        assert_eq!(amount(&h), mb, "{button}");
    }
}

/// Every stored percent shows an amount that stores the same percent again, so OK never moves the setting.
#[test]
fn a_stored_percent_survives_its_amount() {
    for available in [4000.0, 12082.0, 16303.0, 130_163.0] {
        for percent in 1..=100_u32 {
            let shown = super::whole_mb(available * f64::from(percent) / 100.0);
            assert_eq!(super::memory_percent_of(shown, available), percent, "{percent}% of {available}");
        }
    }
}

#[test]
fn the_bar_runs_from_the_least_amount_to_the_whole_machine() {
    let mut h = rows(Some(RAM_MB), 70);
    assert!(!disabled(&h, LESS) && !disabled(&h, MORE));
    drag_to_end(&mut h, false);
    assert_eq!((amount(&h), percent(&h)), (96.0, 1));
    assert!(disabled(&h, LESS) && !disabled(&h, MORE), "- is greyed at the minimum");
    drag_to_end(&mut h, true);
    assert_eq!((amount(&h), percent(&h)), (RAM_MB as f64, 100));
    assert!(disabled(&h, MORE) && !disabled(&h, LESS), "+ is greyed at the maximum");
}

/// The least amount is a stop of its own, so it can be reached from a stored 1 % too.
#[test]
fn the_bar_reaches_the_least_amount_from_one_percent() {
    let mut h = rows(Some(RAM_MB), 1);
    assert_eq!(amount(&h), 120.0);
    drag_to_end(&mut h, false);
    assert_eq!((amount(&h), percent(&h)), (96.0, 1));
    // More than one percent of this machine.
    let mut h = rows(Some(8192), 70);
    type_amount(&mut h, "100");
    drag_to_end(&mut h, false);
    assert_eq!((amount(&h), percent(&h)), (96.0, 1));
}

/// Left and Right on the bar move the setting by one percent each, from a stored percent, from a typed amount between
/// two, and away from the least amount: 96 MB is more than one percent of 8192 MB and less than one of the others.
#[test]
fn an_arrow_key_on_the_bar_moves_one_percent() {
    for (ram, after_least) in [(8192, 2), (RAM_MB, 1), (19200, 1)] {
        let mut h = rows(Some(ram), 34);
        let key = |h: &mut Rows, key, expected: u32| {
            h.get_by_role_and_label(Role::Slider, AMOUNT).focus();
            h.run_steps(2);
            h.key_press(key);
            h.run_steps(3);
            assert_eq!(percent(h), expected, "{key:?} on {ram} MB");
            assert_eq!(amount(h), super::whole_mb(ram as f64 * f64::from(expected) / 100.0), "the amount of that percent");
        };
        key(&mut h, egui::Key::ArrowLeft, 33);
        key(&mut h, egui::Key::ArrowRight, 34);
        key(&mut h, egui::Key::ArrowRight, 35);
        type_amount(&mut h, &(ram * 497 / 1000).to_string());
        assert_eq!(percent(&h), 49);
        key(&mut h, egui::Key::ArrowRight, 50);
        drag_to_end(&mut h, false);
        assert_eq!(amount(&h), 96.0);
        key(&mut h, egui::Key::ArrowRight, after_least);
        type_amount(&mut h, "100");
        assert_eq!(percent(&h), 1, "above the least amount, below the next percent");
        key(&mut h, egui::Key::ArrowRight, 2);
    }
}

/// The browser reports no memory size: the amount in MB is the setting there, with nothing about a share.
#[test]
fn without_a_known_memory_size_the_page_keeps_the_field_in_mb() {
    let mut h = rows(None, 70);
    assert!(h.query_by_role_and_label(Role::SpinButton, AMOUNT).is_none());
    assert!(h.query_all_by_role(Role::Slider).next().is_none());
    let field = "Per-document RAM limit (MB)";
    h.get_by_role_and_label(Role::SpinButton, field).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("1024".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(h.state().get::<u32>(MEMORY_MB), Some(1024));
}

/// The memory PhotoCraft can reach here in MB, where the page shows a share of it.
fn machine_mb() -> Option<u64> {
    photocraft_engine::memory::reachable_memory().map(|ram| ram >> 20).filter(|ram| *ram as f64 > super::MEMORY_LEAST_MB)
}

/// An amount between two percents stores the default's percent, so the reset changes no setting but still has to put the
/// default's amount back.
#[test]
fn reset_section_shows_the_default_amount_again() {
    let Some(ram) = machine_mb() else { return };
    let mut h = window_tests::prefs_harness(&Arc::new(MemoryFiles::new()), "performance", egui::vec2(1600.0, 1000.0), |_| {});
    let shown = |h: &Harness<'static, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::SpinButton, AMOUNT).accesskit_node().numeric_value().unwrap();
    let default = shown(&h);
    let typed = default + (ram / 200) as f64;
    h.get_by_role_and_label(Role::SpinButton, AMOUNT).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(typed.to_string()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(shown(&h), typed);
    h.get_by_role_and_label(Role::Button, "Reset Section").click();
    h.run_steps(4);
    assert_eq!(shown(&h), default);
}

/// Through the window: Apply stores the percent, and a window opened again shows that percent's amount.
#[test]
fn apply_stores_the_percent_and_a_reopened_window_shows_its_amount() {
    let Some(ram) = machine_mb() else { return };
    let mut h = window_tests::prefs_harness(&Arc::new(MemoryFiles::new()), "performance", egui::vec2(1600.0, 1000.0), |_| {});
    let shown = |h: &Harness<'static, Box<PhotocraftApp>>| h.get_by_role_and_label(Role::SpinButton, AMOUNT).accesskit_node().numeric_value().unwrap();
    let fifty_and_a_bit = ram / 2 + ram / 200;
    h.get_by_role_and_label(Role::SpinButton, AMOUNT).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(fifty_and_a_bit.to_string()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(shown(&h), fifty_and_a_bit as f64);
    apply_window(h.state_mut()).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.prefs().performance.memory_usage_percent, Some(50));
    forget_memory_amount(&h.ctx);
    h.run_steps(3);
    assert_eq!(shown(&h), (ram as f64 / 2.0).floor());
}
