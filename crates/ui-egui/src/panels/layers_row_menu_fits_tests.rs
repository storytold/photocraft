//! A layer row's right-click menu that would fit the window shows every entry without scrolling, wherever the row
//! is (#15552): in a 1600 x 1000 window a row whose menu fits neither above nor below the pointer gets the menu at its
//! full height over the pointer, not capped to one side's room with scroll strips.

use egui::accesskit::Role;
use egui::{Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, name_point, right_click};

const WINDOW: egui::Vec2 = egui::vec2(1600.0, 1000.0);

/// The real window at 1600 x 1000 on a document with a Background and 24 layers.
fn harness() -> H {
    let mut s = Session::new();
    // The full menu, the taller one.
    s.execute("prefs.set", json!({"path": "interface.simplifiedLayerMenus", "value": false})).unwrap();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    for i in 1..=24 {
        s.execute("layer.new.layer", json!({"name": format!("Layer {i}")})).unwrap();
    }
    let mut h = Harness::builder().with_size(WINDOW).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    // With the panels above it collapsed, the Layers panel's rows run from about the middle of the window to its bottom.
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.run_steps(8);
    h
}

/// The pixel layer rows (Background left out: it has its own shorter menu) drawn whole, top to bottom, as (name, rect).
fn whole_rows(h: &H) -> Vec<(String, Rect)> {
    let mut rows: Vec<_> = h.query_all_by_role(Role::TreeItem).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect())).collect();
    let full = rows.iter().map(|(_, r)| r.height()).fold(0.0, f32::max);
    rows.retain(|(name, r)| name.starts_with("Layer ") && r.height() >= full - 0.5);
    rows.sort_by(|a, b| a.1.center().y.total_cmp(&b.1.center().y));
    rows
}

/// Right-clicks the row named `name` and returns the pointer, the open menu's rect and its entries.
fn open_menu(h: &mut H, name: &str) -> (Pos2, Rect, Vec<(String, Rect)>) {
    let at = name_point(h, name);
    right_click(h, at);
    let menu = h.query_all_by_role(Role::Menu).map(|n| n.rect()).find(|r| r.x_range().contains(at.x)).expect("the row menu is open");
    let items = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect()))
        .filter(|(_, r)| r.intersects(menu))
        .collect();
    (at, menu, items)
}

/// The menu is inside the window and draws its last entries and every entry inside its rect.
fn assert_whole(menu: Rect, items: &[(String, Rect)]) {
    let window = Rect::from_min_size(pos2(0.0, 0.0), WINDOW);
    assert!(window.contains_rect(menu), "the menu {menu:?} is inside the window");
    for last in ["Rename Layer…", "Label Color"] {
        assert!(items.iter().any(|(label, _)| label == last), "{last} is drawn in the menu: {items:?}");
    }
    let room = menu.expand2(vec2(0.5, 0.5));
    for (label, rect) in items {
        assert!(room.contains_rect(*rect), "{label} {rect:?} is inside the menu {menu:?}");
    }
}

#[test]
fn row_menu_that_fits_the_window_shows_every_entry_without_scrolling_wherever_the_row_is() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness();
    let rows = whole_rows(&h);
    // The same menu on the lowest row, near the bottom of the window, fits above the pointer: every entry, at its
    // full height.
    let (lowest, row) = rows.last().cloned().expect("the Layers panel draws rows");
    assert!(row.center().y > WINDOW.y * 0.75, "the row {lowest} {row:?} is near the bottom of the window");
    let (_, whole, every) = open_menu(&mut h, &lowest);
    assert_whole(whole, &every);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);

    let middle = |r: &Rect| (r.center().y - WINDOW.y / 2.0).abs();
    let (name, _) = rows.into_iter().min_by(|a, b| middle(&a.1).total_cmp(&middle(&b.1))).expect("the Layers panel draws rows");
    let (at, menu, items) = open_menu(&mut h, &name);
    let height = whole.height();
    assert!(height > at.y && height > WINDOW.y - at.y, "the menu, {height} tall, fits neither above nor below the pointer {at:?}");
    assert_whole(menu, &items);
    assert!(menu.height() >= whole.height() - 0.5, "the menu {menu:?} is as tall as where it fits, {whole:?}: not capped");
    assert_eq!(items.len(), every.len(), "the menu over the pointer has every entry");
    for ((label, shown), (_, full)) in items.iter().zip(&every) {
        // A capped menu scrolls: the rows out of its view are clipped to nothing.
        assert!(shown.height() >= full.height() - 0.5, "{label} {shown:?} is drawn as tall as in the whole menu ({full:?}), not scrolled out");
    }
}
