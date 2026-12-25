//! #28302: a double click on the tab of a panel row below the documents minimizes the row to its tab strip, where
//! another row lies below it, and the documents take the space.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn tab(h: &AppHarness, name: &str) -> Rect {
    let mut tabs = h.query_all_by_role(Role::Tab);
    tabs.find(|node| node.accesskit_node().label().as_deref() == Some(name)).unwrap_or_else(|| panic!("the {name} tab")).rect()
}

fn double_click_tab(h: &mut AppHarness, name: &str) {
    let pos = tab(h, name).center();
    h.event(Event::PointerMoved(pos));
    h.run_steps(4);
    for pressed in [true, false, true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(6);
}

#[test]
fn a_double_click_minimizes_the_upper_row_below_the_documents_and_a_restart_keeps_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    for (panel, anchor) in [("channels", "canvas"), ("paths", "channels")] {
        let below = json!({"panel": panel, "anchor": anchor, "zone": "bottom"});
        crate::menus::invoke(h.state_mut(), &ctx, "window.panel.move", below).unwrap();
    }
    h.run_steps(6);
    let tops = |h: &AppHarness| [tab(h, "Channels").top(), tab(h, "Paths").top()];
    let minimized = |app: &PhotocraftApp| app.ui.docking.layout().minimized(&"channels".to_owned());
    let open = tops(&h);

    double_click_tab(&mut h, "Channels");
    assert!(minimized(h.state()));
    let shown = tops(&h);
    assert!(shown[0] > open[0] + 1.0 && (shown[1] - open[1]).abs() < 1.0, "the documents grow, Paths stays: {open:?} to {shown:?}");

    let saved = panel_docking::snapshot(h.state());
    let mut restarted = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    panel_docking::load(&mut restarted, &saved);
    assert!(minimized(&restarted));

    double_click_tab(&mut h, "Channels");
    assert!((tops(&h)[0] - open[0]).abs() < 1.0, "the row opens at its old height");
}
