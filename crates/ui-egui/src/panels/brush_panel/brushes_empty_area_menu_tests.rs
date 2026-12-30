//! A right-click on the empty area below the Brushes panel's rows opens no menu, so its Delete cannot remove a preset
//! that was not clicked; a preset, a group and the menu key open their menu (#27165).

use craft::ui::patterns::presets::PresetView;
use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::app::framework::BuildApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const WINDOW: Vec2 = vec2(400.0, 700.0);

fn kit(name: &str) -> paint::BrushPreset {
    paint::BrushPreset { name: name.into(), brush: Default::default(), builtin: false, group: "Kit".into(), folder: Vec::new(), captures: Default::default() }
}

/// The Brushes panel alone in a window with room below its rows, in `view`, listing Kit: Alpha, Beta, with Beta clicked.
fn panel(view: PresetView) -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    *app.session.tools.presets = std::sync::Arc::new(vec![kit("Alpha"), kit("Beta")]);
    app.ui.brushes_panel.view = view;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(WINDOW).build_app(
        move |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            (crate::panels::registry::entry("brushes").expect("the Brushes panel").body)(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let beta = row(&h, "Beta").center();
    click(&mut h, beta, PointerButton::Primary);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Beta"), "{view:?}: Beta is selected");
    h
}

/// The first row or tile whose accessible name contains `name`.
fn row(h: &App, name: &str) -> Rect {
    h.query_all(egui_kittest::kittest::by().label_contains(name)).next().unwrap_or_else(|| panic!("the Brushes panel lists {name}")).rect()
}

/// The list or grid that holds the rows.
fn list(h: &App) -> Rect {
    let row = h.query_all(egui_kittest::kittest::by().label_contains("Beta")).next().expect("the Brushes panel lists Beta");
    let mut node = row.parent();
    while let Some(at) = node {
        if matches!(at.accesskit_node().role(), Role::ListBox | Role::List | Role::Tree) {
            return at.rect();
        }
        node = at.parent();
    }
    panic!("the rows sit in a list");
}

/// A point of the panel's list well below its last row.
fn empty_area(h: &App) -> Pos2 {
    let at = pos2(WINDOW.x / 2.0, WINDOW.y * 0.7);
    assert!(row(h, "Beta").bottom() + 20.0 < at.y, "the point is below the last row");
    assert!(list(h).contains(at), "the point is inside the list {:?}", list(h));
    at
}

fn click(h: &mut App, at: Pos2, button: PointerButton) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Whether an open menu has an item labelled exactly `label`.
fn has_menu_item(h: &App, label: &str) -> bool {
    h.query_all_by_role(Role::MenuItem).any(|node| node.accesskit_node().label().is_some_and(|l| l == label))
}

/// Whether a preset's or a group's menu is open.
fn menu_open(h: &App) -> bool {
    has_menu_item(h, "Delete") || has_menu_item(h, "Delete Group")
}

#[test]
fn a_right_click_below_the_rows_opens_no_menu() {
    for view in [PresetView::List, PresetView::Grid] {
        let mut h = panel(view);
        let below = empty_area(&h);
        click(&mut h, below, PointerButton::Secondary);
        assert!(!menu_open(&h), "{view:?}: the empty area opens no menu");
        assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Beta"), "{view:?}: the selection stays");

        // Neither does it bring back the menu of the row that was asked before.
        let alpha = row(&h, "Alpha").center();
        click(&mut h, alpha, PointerButton::Secondary);
        assert!(has_menu_item(&h, "Delete"), "{view:?}: a preset opens its own menu");
        click(&mut h, below, PointerButton::Secondary);
        assert!(!menu_open(&h), "{view:?}: the empty area closes the open menu and opens none");
    }
}

#[test]
fn a_group_and_the_menu_key_still_open_their_menu() {
    for view in [PresetView::List, PresetView::Grid] {
        let mut h = panel(view);
        h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
        h.run_steps(3);
        assert!(menu_open(&h), "{view:?}: the menu key opens the selected preset's menu");
        let delete = h.get_by_role_and_label(Role::MenuItem, "Delete").rect().center();
        click(&mut h, delete, PointerButton::Primary);
        let names: Vec<String> = h.state().session.tools.presets.iter().map(|p| p.name.clone()).collect();
        assert_eq!(names, ["Alpha"], "{view:?}: its Delete deletes the selected preset");

        let mut h = panel(view);
        let group = row(&h, "Kit").center();
        click(&mut h, group, PointerButton::Secondary);
        assert!(has_menu_item(&h, "Delete Group"), "{view:?}: a group opens its own menu");
    }
}
