//! #28359: a bristle tip's own page in Brush Settings, and the tips the Dual Brush can't take.

use super::*;
use crate::theme::AppTheme;
use craft::ui::contract::Scroll;
use egui::accesskit::Role;
use egui::{Event, Modifiers, vec2};
use egui_kittest::{Harness, kittest::Queryable};

struct State {
    app: Box<PhotocraftApp>,
    brush: BrushSettings,
    out: SectionOut,
}

fn harness(section: usize, tip: TipShape) -> Harness<'static, State> {
    let mut ready = false;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // Only the bristle preset, so the grid shows it without scrolling.
    app.session.execute("tools.setBrush", serde_json::json!({})).unwrap();
    std::sync::Arc::make_mut(&mut *app.session.tools.presets).retain(|p| p.brush.tip.bristles().is_some());
    let state = State { app, brush: BrushSettings { tip: tip.into(), ..Default::default() }, out: SectionOut::default() };
    let mut h = Harness::builder().with_context(state.app.ctx().clone()).with_size(vec2(340.0, 1400.0)).build_ui_state(
        move |ui, state: &mut State| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            // As `BrushSettingsPanel` shows a page: the tip grid fills what the page's other rows leave (#28353).
            Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                let out = section_body(&mut state.app, ui, &mut state.brush, section, Tool::Brush);
                state.out.merge(out);
            });
        },
        state,
    );
    h.run_steps(3);
    h
}

#[test]
fn a_value_past_a_bristle_range_takes_the_closest_one_and_asks_for_the_alert() {
    let mut h = harness(0, TipShape::Bristle(BristleTip::default()));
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

#[test]
fn a_bristle_tip_is_picked_on_the_tip_page_but_not_for_the_dual_brush() {
    for (section, picked) in [(0, true), (4, false)] {
        let mut h = harness(section, TipShape::Round);
        h.get_all_by_label_contains("Split Bristles").last().expect("the tip is listed").click();
        h.run_steps(3);
        let b = &h.state().brush;
        assert_eq!(b.tip.bristles().is_some(), picked);
        assert!(b.dual_brush.tip.bristles().is_none());
        if picked {
            assert_eq!(b.size, 60.0, "a click loads the tip's own size");
        }
    }
}
