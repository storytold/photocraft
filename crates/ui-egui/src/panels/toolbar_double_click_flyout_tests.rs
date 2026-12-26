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

fn click(h: &mut H, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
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
    click(&mut h, at);
    assert!(rows(&h).is_empty(), "an ordinary single click opens nothing");
    click(&mut h, at);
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
    click(&mut h, at);
    assert_eq!(h.state().ui.tool, Tool::PaintBucket);
    assert!(rows(&h).is_empty(), "the selecting click opens nothing");
    click(&mut h, at);
    h.run_steps(4);
    assert_bucket_group(&h);
}
