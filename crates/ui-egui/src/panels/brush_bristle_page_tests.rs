//! #28359: a bristle tip's own page in Brush Settings, and the tips the Dual Brush can't take.

use super::*;
use crate::theme::AppTheme;
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable};

struct State {
    app: Box<PhotocraftApp>,
    brush: BrushSettings,
    out: SectionOut,
}

fn harness(section: usize, tip: TipShape, preset: &str) -> Harness<'static, State> {
    let mut ready = false;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // Only the one preset, so the grid shows it without scrolling.
    app.session.execute("tools.setBrush", serde_json::json!({})).unwrap();
    std::sync::Arc::make_mut(&mut *app.session.tools.presets).retain(|p| p.name == preset);
    let state = State { app, brush: BrushSettings { tip: tip.into(), ..Default::default() }, out: SectionOut::default() };
    let mut h = Harness::builder().with_context(state.app.ctx().clone()).with_size(vec2(340.0, 1400.0)).build_ui_state(
        move |ui, state: &mut State| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            let out = section_body(&mut state.app, ui, &mut state.brush, section, Tool::Brush);
            state.out.merge(out);
        },
        state,
    );
    h.run_steps(3);
    h
}

#[test]
fn a_value_past_a_bristle_range_takes_the_closest_one_and_asks_for_the_alert() {
    let mut h = harness(0, TipShape::Bristle(BristleTip::default()), "Split Bristles");
    assert!(h.query_by_role_and_label(Role::SpinButton, "Roundness:").is_none(), "no roundness on the bristle page");
    h.get_by_role_and_label(Role::SpinButton, "Thickness").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text("999".into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().brush.tip.bristles().map(|t| t.thickness), Some(2.0));
    assert!(h.state().out.out_of_range.is_some(), "the range alert is asked for");
}

/// #28361: an airbrush tip the same way.
#[test]
fn bristle_and_airbrush_tips_are_picked_on_the_tip_page_but_not_for_the_dual_brush() {
    for (section, name, size) in [(0, "Split Bristles", 60.0), (4, "Split Bristles", 60.0), (0, "Spray Can", 90.0), (4, "Spray Can", 90.0)] {
        let picked = section == 0;
        let mut h = harness(section, TipShape::Round, name);
        h.get_all_by_label_contains(name).last().expect("the tip is listed").click();
        h.run_steps(3);
        let b = &h.state().brush;
        assert_eq!(!b.tip.fits_dual_brush(), picked, "{name}");
        assert!(b.dual_brush.tip.fits_dual_brush());
        if picked {
            assert_eq!(b.size, size, "a click loads the tip's own size");
        }
    }
}

/// #28361: the airbrush page's own rows, and Hardness stops at 1 % there.
#[test]
fn the_airbrush_page_edits_the_spray() {
    let mut h = harness(0, TipShape::Airbrush(AirbrushTip::default()), "Spray Can");
    for label in ["Roundness:", "Angle:"] {
        assert!(h.query_by_role_and_label(Role::SpinButton, label).is_none(), "{label}");
    }
    for (label, typed) in [("Hardness", "0"), ("Distortion", "50"), ("Spatter Amount", "10")] {
        h.get_by_role_and_label(Role::SpinButton, label).click();
        h.run_steps(1);
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
        h.event(Event::Text(typed.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }
    let b = &h.state().brush;
    let want = AirbrushTip { distortion: 0.5, spatter_amount: 10.0, ..Default::default() };
    assert_eq!((b.hardness, b.tip.airbrush()), (0.01, Some(&want)));
    assert!(h.state().out.out_of_range.is_some(), "a Hardness of 0 % asks for the range alert");
}
