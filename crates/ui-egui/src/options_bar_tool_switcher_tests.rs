//! #6245: the options bar's tool icon is the tool switcher: a click opens the group's flyout — the same tools as
//! the toolbar slot, each row the tool's own command with its check on the current one — and picking a row selects
//! that tool. A lone tool's group is the tool alone, so its click opens nothing; hidden off the toolbar a tool's
//! group is empty and its click opens nothing either. The flyout hangs below the icon in a right-to-left language
//! too.

use egui::accesskit::{Role, Toggled};
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The window width the trials use, in points.
const WIDTH: f32 = 1440.0;

/// The roles a menu row can have.
const ROWS: [Role; 3] = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio];

/// The app with a new document and `tool` chosen.
fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(WIDTH, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.ui.tool = tool;
        app
    });
    h.run_steps(8);
    h
}

/// The options bar's tool icon: the toolbar's rail button with the same name is lower down, so the topmost is the
/// bar's (as in `options_bar_lead_centred_tests`).
fn tool_icon(h: &Harness<'_, Box<PhotocraftApp>>, tool: Tool) -> Rect {
    let label = tool.label();
    h.query_all_by_label(label).map(|n| n.rect()).min_by(|a, b| a.top().total_cmp(&b.top())).unwrap_or_else(|| panic!("the options bar shows {label}"))
}

/// Clicks the options bar's tool icon: the topmost button named `label` (the toolbar's rail button with the same
/// name is lower down).
fn click_icon(h: &mut Harness<'_, Box<PhotocraftApp>>, tool: Tool) {
    let label = tool.label();
    let nodes: Vec<_> = h.query_all_by_label(label).collect();
    assert!(!nodes.is_empty(), "the options bar shows {label}");
    let node = nodes.into_iter().min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("a button");
    node.click();
    h.run_steps(6);
}

/// The open menu's rows below the options bar, top to bottom: (name, checked, rect).
fn menu_rows(h: &Harness<'_, Box<PhotocraftApp>>, bar_bottom: f32) -> Vec<(String, bool, Rect)> {
    let mut rows: Vec<(String, bool, Rect)> = ROWS
        .iter()
        .flat_map(|role| h.query_all_by_role(*role))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.accesskit_node().toggled() == Some(Toggled::True), n.rect()))
        .filter(|(_, _, rect)| rect.top() >= bar_bottom)
        .collect();
    rows.sort_by(|a, b| a.2.top().total_cmp(&b.2.top()));
    rows
}

/// The names of the menu's rows.
fn names(rows: &[(String, bool, Rect)]) -> Vec<&str> {
    rows.iter().map(|(n, ..)| n.as_str()).collect()
}

/// Clicks the open menu's row named `name`.
fn pick(h: &mut Harness<'_, Box<PhotocraftApp>>, name: &str) {
    let row = ROWS.iter().find_map(|role| h.query_by_role_and_label(*role, name)).unwrap_or_else(|| panic!("no row {name}"));
    row.click();
    h.run_steps(6);
}

#[test]
fn the_tool_icon_opens_the_group_flyout_with_the_current_tool_checked() {
    let mut h = harness(Tool::RectMarquee);
    let icon = tool_icon(&h, Tool::RectMarquee);
    click_icon(&mut h, Tool::RectMarquee);
    let rows = menu_rows(&h, icon.bottom());
    assert_eq!(
        names(&rows),
        ["Rectangular Marquee Tool", "Elliptical Marquee Tool", "Single Row Marquee Tool", "Single Column Marquee Tool"],
        "{rows:?}"
    );
    let checked: Vec<&str> = rows.iter().filter(|(_, on, _)| *on).map(|(n, ..)| n.as_str()).collect();
    assert_eq!(checked, ["Rectangular Marquee Tool"], "only the current tool is checked");
    assert!(rows.iter().all(|(_, _, r)| r.top() >= icon.bottom()), "the flyout hangs below the icon: {rows:?}");
}

#[test]
fn picking_a_row_selects_that_tool_and_closes_the_flyout() {
    let mut h = harness(Tool::RectMarquee);
    let icon = tool_icon(&h, Tool::RectMarquee);
    click_icon(&mut h, Tool::RectMarquee);
    assert!(!menu_rows(&h, icon.bottom()).is_empty(), "the flyout opened");
    pick(&mut h, "Elliptical Marquee Tool");
    assert_eq!(h.state().ui.tool, Tool::EllipseMarquee, "the flyout switched the tool");
    assert!(menu_rows(&h, icon.bottom()).is_empty(), "the flyout closes");
    // The check follows the new tool.
    click_icon(&mut h, Tool::EllipseMarquee);
    let rows = menu_rows(&h, icon.bottom());
    let checked: Vec<&str> = rows.iter().filter(|(_, on, _)| *on).map(|(n, ..)| n.as_str()).collect();
    assert_eq!(checked, ["Elliptical Marquee Tool"], "the picked row is checked on reopening");
}

#[test]
fn escape_closes_the_flyout() {
    let mut h = harness(Tool::RectMarquee);
    let icon = tool_icon(&h, Tool::RectMarquee);
    click_icon(&mut h, Tool::RectMarquee);
    assert!(!menu_rows(&h, icon.bottom()).is_empty(), "the flyout opened");
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    assert!(menu_rows(&h, icon.bottom()).is_empty(), "Escape closes the flyout");
    assert_eq!(h.state().ui.tool, Tool::RectMarquee, "and leaves the tool alone");
}

#[test]
fn a_lone_tool_opens_nothing() {
    let mut h = harness(Tool::Zoom);
    let icon = tool_icon(&h, Tool::Zoom);
    click_icon(&mut h, Tool::Zoom);
    assert!(menu_rows(&h, icon.bottom()).is_empty(), "the Zoom slot holds one tool, so its click opens nothing");
    assert_eq!(h.state().ui.tool, Tool::Zoom, "and the tool stays");
}

#[test]
fn a_tool_hidden_off_the_toolbar_opens_nothing() {
    let mut h = harness(Tool::Move);
    h.state_mut().session.edit_prefs(|p| p.toolbar.hidden.push("Move".to_owned()));
    h.run_steps(4);
    let icon = tool_icon(&h, Tool::Move);
    click_icon(&mut h, Tool::Move);
    assert!(menu_rows(&h, icon.bottom()).is_empty(), "a hidden tool has no slot, so its click opens nothing");
}

#[test]
fn the_flyout_hangs_below_the_icon_in_a_right_to_left_language() {
    let _direction = crate::text::direction::direction_scope(crate::i18n::Dir::Rtl);
    let mut h = harness(Tool::RectMarquee);
    let icon = tool_icon(&h, Tool::RectMarquee);
    click_icon(&mut h, Tool::RectMarquee);
    let rows = menu_rows(&h, icon.bottom());
    assert!(!rows.is_empty(), "the flyout opens");
    assert!(rows.iter().all(|(_, _, r)| r.top() >= icon.bottom()), "below the icon: {rows:?}");
}