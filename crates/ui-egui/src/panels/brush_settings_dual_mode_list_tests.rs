//! #27450: the Dual Brush's Mode list has eight entries, without Subtract and Height; Texture's list has all ten. A
//! brush that stores one of the two keeps it, and the closed list still names it.

use super::*;
use crate::theme::AppTheme;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

const TEXTURE: usize = 3;
const DUAL_BRUSH: usize = 4;

struct State {
    app: Box<PhotocraftApp>,
    brush: BrushSettings,
    /// How many edit events the passes reported, with or without a history key (a pick is a keyless `Set`).
    events: usize,
}

type H = Harness<'static, State>;

fn harness(section: usize, brush: BrushSettings) -> H {
    let mut ready = false;
    let state = State { app: PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()), brush, events: 0 };
    let mut h = Harness::builder().with_context(state.app.ctx().clone()).with_size(vec2(340.0, 1400.0)).build_ui_state(
        move |ui, state: &mut State| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            let out = section_body(&mut state.app, ui, &mut state.brush, section, Tool::Brush);
            state.events += out.events;
        },
        state,
    );
    h.run_steps(3);
    h
}

fn mode_list<'h>(h: &'h H) -> egui_kittest::Node<'h> {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Mode:")).expect("the Mode list")
}

/// The entries of the open Mode list, top to bottom.
fn open_entries(h: &mut H) -> Vec<String> {
    mode_list(h).click();
    h.run_steps(3);
    let mut rows: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

fn dual(mode: MaskMode) -> BrushSettings {
    let mut b = BrushSettings::default();
    b.dual_brush.enabled = true;
    b.dual_brush.mode = mode;
    b
}

#[test]
fn the_dual_brush_mode_list_leaves_out_subtract_and_height() {
    let mut h = harness(DUAL_BRUSH, dual(MaskMode::Multiply));
    assert_eq!(open_entries(&mut h), ["Multiply", "Darken", "Overlay", "Color Dodge", "Color Burn", "Linear Burn", "Hard Mix", "Linear Height"]);
}

#[test]
fn the_texture_mode_list_keeps_all_ten_modes() {
    let mut h = harness(TEXTURE, BrushSettings::default());
    assert_eq!(
        open_entries(&mut h),
        ["Multiply", "Subtract", "Darken", "Overlay", "Color Dodge", "Color Burn", "Linear Burn", "Hard Mix", "Linear Height", "Height"]
    );
}

#[test]
fn a_stored_mode_the_dual_list_leaves_out_is_still_named_and_survives_opening_the_list() {
    for (mode, name) in [(MaskMode::Subtract, "Subtract"), (MaskMode::Height, "Height")] {
        let mut h = harness(DUAL_BRUSH, dual(mode));
        assert_eq!(mode_list(&h).accesskit_node().value().as_deref(), Some(name), "the closed list names the stored mode");
        assert!(!open_entries(&mut h).contains(&name.to_owned()), "{name} is not offered");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().brush, dual(mode), "{name} stays stored");
        assert_eq!(h.state().events, 0, "opening the list with {name} stored reports no edit");
    }
}

#[test]
fn a_mode_picked_over_a_stored_subtract_replaces_it() {
    let mut h = harness(DUAL_BRUSH, dual(MaskMode::Subtract));
    open_entries(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Hard Mix").click();
    h.run_steps(3);
    assert_eq!(h.state().brush.dual_brush.mode, MaskMode::HardMix);
    assert!(h.state().events > 0, "a pick is counted as an edit event");
    assert_eq!(mode_list(&h).accesskit_node().value().as_deref(), Some("Hard Mix"));
}
