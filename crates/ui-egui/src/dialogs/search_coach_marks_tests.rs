//! Holding the pointer over a Search result points at where the tool or command lives in the window (#26896).

use egui::accesskit::Role;
use egui::{Event, Key, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

fn point_at(h: &mut App, row: &str) {
    let at = h.get_by_role_and_label(Role::ListBoxOption, row).rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
}

/// The callout's text and box.
fn callout(h: &App) -> Option<(String, Rect)> {
    let marked = h.state().ui.palette.pointed.is_some();
    h.query_all_by_role(Role::Tooltip).find(|_| marked).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
}

fn type_query(h: &mut App, query: &str) {
    h.state_mut().ui.palette.search = Default::default();
    h.run_steps(4);
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.event(Event::Text(query.into()));
    h.run_steps(6);
}

#[test]
fn pointing_at_a_result_shows_its_toolbar_slot_or_its_menu_until_the_next_action() {
    let mut h: App = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|prefs| prefs.general.automatically_check_updates = false);
        session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default())
    });
    h.run_steps(6);
    h.state_mut().ui.palette.open = true;
    type_query(&mut h, "crop tool");
    assert_eq!(callout(&h), None);

    // The Crop slot shows the Crop Tool and hides the Perspective Crop Tool.
    let slot = h.get_by_role_and_label(Role::Button, "Crop Tool").rect();
    point_at(&mut h, "Crop Tool");
    let (text, at) = callout(&h).expect("a callout");
    assert_eq!(text, "Crop Tool");
    assert!(at.left() >= slot.right() && at.y_range().contains(slot.center().y), "{at:?} is beside {slot:?}");
    point_at(&mut h, "Perspective Crop Tool");
    assert_eq!(callout(&h).expect("a callout").0, "Perspective Crop Tool (click and hold to reveal)");
    h.event(Event::PointerMoved(egui::pos2(640.0, 400.0)));
    h.run_steps(4);
    assert!(callout(&h).is_some(), "it stays when the pointer leaves the rows");

    type_query(&mut h, "levels");
    point_at(&mut h, "Levels\u{2026} Adjustments");
    let (text, at) = callout(&h).expect("a callout");
    assert_eq!(text, "Image > Adjustments > Levels\u{2026}");
    let title = h.get_by_role_and_label(Role::MenuItem, "Image").rect();
    assert!(at.top() >= title.bottom() && at.x_range().intersects(title.x_range()), "{at:?} is under {title:?}");
    h.key_press(Key::F24);
    h.run_steps(4);
    assert_eq!(callout(&h), None, "a key takes it away, and the resting pointer does not bring it back");

    h.state_mut().session.edit_prefs(|prefs| prefs.search.location_coach_marks = false);
    point_at(&mut h, "Levels\u{2026} New Adjustment Layer");
    assert_eq!(h.query_all_by_role(Role::Tooltip).count(), 0, "the switch turns it off");
}
