//! #17745: an ordinary double-click on a tool's toolbar button opens its group's flyout with that tool checked; a single
//! click on the active tool opens nothing.

use super::*;
use egui::accesskit::{Role, Toggled};
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(current: Tool) -> H {
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        crate::canvas::testing::not_a_mac(&cc.egui_ctx);
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.ui.remember_group_tool(Tool::PaintBucket);
        app.ui.tool = current;
        app
    });
    h.run_steps(4);
    h
}

fn slot(h: &H, label: &str) -> egui::Pos2 {
    h.query_all_by_label(label).rfind(|node| node.rect().width() >= 16.0).expect("the tool's rail button").rect().center()
}

fn click(h: &mut H, at: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers });
        h.run_steps(1);
    }
}

fn rows(h: &H) -> Vec<(String, Option<Toggled>)> {
    h.query_all_by_role(Role::MenuItemCheckBox).map(|row| (row.accesskit_node().label().unwrap_or_default(), row.accesskit_node().toggled())).collect()
}

fn assert_bucket_group(h: &H) {
    let rows = rows(h);
    assert_eq!(rows.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Gradient Tool", "Paint Bucket Tool", "Outline Fill Tool"]);
    assert_eq!(rows.iter().filter(|(_, on)| *on == Some(Toggled::True)).map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Paint Bucket Tool"]);
}

#[test]
fn an_active_bucket_single_click_stays_closed_and_double_click_opens_its_checked_group() {
    let mut h = harness(Tool::PaintBucket);
    let at = slot(&h, "Paint Bucket Tool");
    let doc = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let view = h.state().ui.views[0].clone();
    click(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    assert!(rows(&h).is_empty(), "an ordinary single click opens nothing");
    click(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    h.run_steps(4);
    assert_bucket_group(&h);
    assert_eq!(h.state().ui.tool, Tool::PaintBucket);
    assert_eq!(h.state().session.active().unwrap().doc, doc);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    assert_eq!(h.state().ui.views[0], view);
}

/// The reference application opens the group also when the double-click's first click selects the tool.
#[test]
fn a_double_click_on_an_inactive_bucket_selects_it_and_opens_its_group() {
    let mut h = harness(Tool::Move);
    let at = slot(&h, "Paint Bucket Tool");
    click(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::PaintBucket);
    assert!(rows(&h).is_empty(), "the selecting click opens nothing");
    click(&mut h, at, PointerButton::Primary, Modifiers::NONE);
    h.run_steps(4);
    assert_bucket_group(&h);
}

/// Every group takes the gesture, a one-tool slot (Zoom) with a one-row flyout, and Zoom keeps its 100 % action.
#[test]
fn other_groups_open_on_a_double_click_and_modified_pairs_do_not() {
    for (tool, label) in [(Tool::Gradient, "Gradient Tool"), (Tool::Rectangle, "Rectangle Tool"), (Tool::Zoom, "Zoom Tool")] {
        let mut h = harness(tool);
        let at = slot(&h, label);
        click(&mut h, at, PointerButton::Primary, Modifiers::NONE);
        click(&mut h, at, PointerButton::Primary, Modifiers::NONE);
        h.run_steps(4);
        let rows = rows(&h);
        let checked: Vec<_> = rows.iter().filter(|(_, on)| *on == Some(Toggled::True)).map(|(name, _)| name.as_str()).collect();
        assert_eq!(checked, [label], "{label}: the group opens with the tool checked");
        if tool == Tool::Zoom {
            assert_eq!(rows.len(), 1, "Zoom stands alone in its slot");
        }
    }
    for modifiers in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::COMMAND, Modifiers::ALT] {
        let mut h = harness(Tool::PaintBucket);
        let at = slot(&h, "Paint Bucket Tool");
        click(&mut h, at, PointerButton::Primary, modifiers);
        click(&mut h, at, PointerButton::Primary, modifiers);
        h.run_steps(4);
        assert!(rows(&h).is_empty(), "modified pairs do not open a flyout: {modifiers:?}");
    }
}

#[test]
fn the_existing_bucket_context_click_still_opens_the_group() {
    let mut h = harness(Tool::PaintBucket);
    let at = slot(&h, "Paint Bucket Tool");
    click(&mut h, at, PointerButton::Secondary, Modifiers::NONE);
    h.run_steps(4);
    assert_bucket_group(&h);
}
