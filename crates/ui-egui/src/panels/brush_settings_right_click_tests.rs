//! #27464: in Brush Settings a right-click acts as a left click on a section's label and on a tip of the Brush Tip
//! Shape grid, and opens no menu.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type Panel = Harness<'static, Box<PhotocraftApp>>;

const TIP_SHAPE: usize = 0;
const TEXTURE: usize = 3;
const DUAL_BRUSH: usize = 4;

/// A built-in preset whose tip differs from the brush the app starts with.
const PRESET: &str = "Hard Round Fine";

/// The panel `id` as the dock draws it, with the Brush Settings page `section` open.
fn panel(id: &'static str, section: usize) -> Panel {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    // The Move tool, a new window's, greys the whole panel (#27445).
    app.ui.tool = crate::state::Tool::Brush;
    app.ui.brush_section = section;
    // The page of a section that is off is greyed and takes no clicks.
    app.session.tools.brush.dual_brush.enabled = section == DUAL_BRUSH;
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 820.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (crate::panels::registry::entry(id).expect("the panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

fn menu_open(h: &Panel) -> bool {
    h.query_all_by_role(Role::MenuItem).next().is_some()
}

/// The row or tile of the section, tip or preset `name`; a tip's label adds its size ("Hard Round Fine, 5 px").
fn item<'h>(h: &'h Panel, name: &str) -> egui_kittest::Node<'h> {
    let named = |label: &str| label.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(", "));
    let rows = h.query_all_by_role(Role::ListItem).chain(h.query_all_by_role(Role::TreeItem));
    let mut items = rows.filter(|node| node.accesskit_node().label().as_deref().is_some_and(named));
    items.next().unwrap_or_else(|| panic!("{name} is listed"))
}

fn tip(h: &Panel) -> [f32; 3] {
    let brush = &h.state().session.tools.brush;
    [brush.size, brush.hardness, brush.spacing]
}

fn ticked(h: &Panel, section: &str) -> bool {
    let label = format!("Enable {section}");
    let node = h.query_all_by_role(Role::CheckBox).find(|node| node.accesskit_node().label().as_deref() == Some(label.as_str()));
    node.expect("the section's box").accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn a_right_click_on_a_section_opens_its_page_and_turns_it_on() {
    let mut h = panel("brushSettings", TIP_SHAPE);
    assert!(!ticked(&h, "Texture"), "Texture starts off");
    // The second click finds the section on, and leaves it on.
    for _ in 0..2 {
        item(&h, "Texture").click_secondary();
        h.run_steps(3);
        assert_eq!(h.state().ui.brush_section, TEXTURE, "the page opens");
        assert!(h.state().session.tools.brush.texture.enabled && ticked(&h, "Texture"), "the section is on");
        assert!(!menu_open(&h), "no menu");
    }
}

#[test]
fn a_right_click_on_a_tip_loads_it_as_a_left_click_does() {
    let mut left = panel("brushSettings", TIP_SHAPE);
    let start = tip(&left);
    item(&left, PRESET).click();
    left.run_steps(3);
    let mut right = panel("brushSettings", TIP_SHAPE);
    item(&right, PRESET).click_secondary();
    right.run_steps(3);

    let preset = right.state().session.tools.presets.iter().find(|p| p.name == PRESET).expect("the preset");
    let expected = [preset.brush.size, preset.brush.hardness, preset.brush.spacing];
    assert_ne!(expected, start, "another tip than the one in use");
    assert_eq!(tip(&right), expected, "the tip's size, hardness and spacing");
    assert!(!menu_open(&right), "no menu");
    assert_eq!(right.state().session.tools.brush, left.state().session.tools.brush);
    assert_eq!(right.state().session.tools.current_preset, left.state().session.tools.current_preset);
}

#[test]
fn the_dual_brush_grid_and_the_brushes_panel_keep_their_right_click_menu() {
    for (id, section) in [("brushSettings", DUAL_BRUSH), ("brushes", TIP_SHAPE)] {
        let mut h = panel(id, section);
        if id == "brushes" {
            h.get_by_label("Expand General Brushes").click();
            h.run_steps(3);
        }
        let before = h.state().session.tools.brush.clone();
        item(&h, PRESET).click_secondary();
        h.run_steps(3);
        assert!(menu_open(&h), "{id}: the menu opens");
        assert_eq!(h.state().session.tools.brush, before, "{id}: the brush stays");
    }
}
