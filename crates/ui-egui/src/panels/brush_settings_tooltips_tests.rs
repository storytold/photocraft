//! #27461: every lock in Brush Settings says in its tooltip which row's settings it locks, and the Brushes row says
//! what a click on it does. The tooltips are read as they show under a resting pointer.

use std::collections::HashSet;

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::BrushSettings;

use super::brush_panel::{SECTIONS, section_lock};
use crate::PhotocraftApp;
use crate::theme::AppTheme;

/// The rows with a lock, by index and name.
fn lock_rows() -> Vec<(usize, &'static str)> {
    let mut brush = BrushSettings::default();
    (0..SECTIONS.len()).filter(|i| section_lock(&mut brush, *i).is_some()).map(|i| (i, SECTIONS[i].0)).collect()
}

/// The Brush Settings panel as the dock draws it, with every lock open or closed.
fn panel(locked: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (i, name) in lock_rows() {
        *section_lock(&mut app.session.tools.brush, i).expect(name) = locked;
    }
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 820.0)).with_step_dt(0.25).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (super::registry::entry("brushSettings").expect("the Brush Settings panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// The tooltip shown while the pointer rests on the control named `label`, after the tooltip delay.
fn tooltip(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) -> String {
    let at = h.query_all_by_label(label).next().unwrap_or_else(|| panic!("the panel shows {label}")).rect().center();
    h.event(egui::Event::PointerGone);
    h.run_steps(2);
    h.hover_at(at);
    // The harness clock steps a quarter of a second, so a few steps pass the tooltip delay.
    h.run_steps(6);
    h.query_all_by_role(Role::Tooltip).find_map(|node| node.accesskit_node().label()).unwrap_or_else(|| panic!("{label} has a tooltip"))
}

#[test]
fn every_lock_names_its_row_and_says_what_a_click_does() {
    let rows = lock_rows();
    assert!(!rows.is_empty(), "the panel has locks");
    let mut texts = HashSet::new();
    for locked in [false, true] {
        let mut h = panel(locked);
        for (_, name) in &rows {
            let tip = tooltip(&mut h, &format!("Lock: {name}"));
            assert!(tip.contains(name), "the lock of {name} names it: {tip}");
            assert_eq!(tip.starts_with("Unlock"), locked, "{name}: only a closed lock says that a click unlocks: {tip}");
            assert!(texts.insert(tip.clone()), "no two locks show the same text: {tip}");
        }
    }
}

#[test]
fn the_brushes_row_says_that_it_shows_the_brushes_panel() {
    let tip = tooltip(&mut panel(false), "Brushes");
    assert!(tip.contains("Brushes panel"), "{tip}");
}
