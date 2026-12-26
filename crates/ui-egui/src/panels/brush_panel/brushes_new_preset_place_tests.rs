//! The Brushes panel's New puts the preset into the group selected by a click on its row, and after the current preset
//! once that is the selected row (#28236).

use craft::ui::patterns::presets::PresetView;
use egui::PointerButton;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::*;
use crate::input::shortcut_dispatch::tests::app_harness;

fn row(name: &str, group: &str) -> BrushPreset {
    BrushPreset { name: name.into(), brush: Default::default(), builtin: false, group: group.into(), folder: Vec::new(), captures: Default::default() }
}

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    let panel = crate::panel_docking::probe::group_rect(h, "brushes").expect("the Brushes panel is drawn");
    let at = h
        .query_all(egui_kittest::kittest::by().label(label))
        .map(|node| node.rect().center())
        .find(|at| panel.contains(*at))
        .unwrap_or_else(|| panic!("the Brushes panel shows {label}"));
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(2);
    }
    h.run_steps(3);
}

/// Clicks New and OK, and gives the group and name of the row before the preset this made, and its own group.
fn new_preset(h: &mut Harness<'_, Box<PhotocraftApp>>) -> (String, String) {
    click(h, "New");
    let id = h.state().framework.dialogs.stack().ids().last().expect("the New Brush dialog is open");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("OK");
    h.run_steps(4);
    let tools = &h.state().session.tools;
    let at = tools.current_preset_index().expect("the new preset is current");
    (tools.presets[at].group.clone(), tools.presets[at - 1].name.clone())
}

#[test]
fn new_goes_into_the_group_clicked_then_after_the_preset_it_made() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).expect("a document");
    *app.session.tools.presets = std::sync::Arc::new(vec![row("Alpha", "Kit"), row("Gamma", "More"), row("Delta", "More"), row("Last", "End")]);
    app.ui.brushes_panel.view = PresetView::List;
    app.run("window.panel.brushes", json!({})).expect("the Brushes panel shows");
    let mut h = app_harness(app);
    h.run_steps(4);
    click(&mut h, "Alpha, 20 px");
    assert_eq!(new_preset(&mut h), ("Kit".into(), "Alpha".into()), "after the preset picked");
    click(&mut h, "More, 2 presets");
    assert_eq!(new_preset(&mut h), ("More".into(), "Delta".into()), "into the group selected");
    let made = h.state().session.tools.current_preset.clone().expect("a current preset");
    assert_eq!(new_preset(&mut h), ("More".into(), made), "after the one just made");
}

/// While the remembered preset has not loaded, a preset in the list that shares its name gives a new one no place; a row
/// the user selected still does.
#[test]
fn a_preset_that_has_not_loaded_is_no_place_for_a_new_one() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    *app.session.tools.presets = std::sync::Arc::new(vec![row("Alpha", "Kit"), row("Beta", "Kit")]);
    app.run("tools.setBrush", json!({"preset": "Alpha"})).expect("Alpha is current");
    assert_eq!(panel_selection(&app).items, [BrushKey::preset("Alpha", 0)]);
    app.session.tools.pending_preset_entry = Some((Some("Alpha".into()), 0));
    assert!(panel_selection(&app).items.is_empty());
    let picked = BrushKey::preset("Beta", 0);
    app.ui.brushes_selection = Some((current_key(&app.session.tools), Selection::single(picked.clone())));
    assert_eq!(panel_selection(&app).items, [picked]);
}

/// A right-click selects a row without loading it, and Escape closes the row menu.
fn right_click(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    let panel = crate::panel_docking::probe::group_rect(h, "brushes").expect("the Brushes panel is drawn");
    let at = h
        .query_all(egui_kittest::kittest::by().label(label))
        .map(|node| node.rect().center())
        .find(|at| panel.contains(*at))
        .unwrap_or_else(|| panic!("the Brushes panel shows {label}"));
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Default::default() });
        h.run_steps(2);
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
}

/// A preset made with the current preset's own name and place keeps the key of the current preset: the selected row
/// that was right-clicked is then given up, and the next New goes after the one just made, not after that row.
#[test]
fn a_new_preset_that_keeps_the_current_key_takes_the_outline_and_the_next_one_goes_after_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).expect("a document");
    *app.session.tools.presets = std::sync::Arc::new(vec![row("Bee", "Kit"), row("Ay", "Kit"), row("Last", "Kit")]);
    // New needs a tool with a brush preset, and a right-click picks no tool.
    app.ui.tool = Tool::Brush;
    app.run("tools.setBrush", json!({"preset": "Ay"})).expect("Ay is current");
    app.ui.brushes_panel.view = PresetView::List;
    app.run("window.panel.brushes", json!({})).expect("the Brushes panel shows");
    let mut h = app_harness(app);
    h.run_steps(4);
    right_click(&mut h, "Bee, 20 px");
    click(&mut h, "New");
    let id = h.state().framework.dialogs.stack().ids().last().expect("the New Brush dialog is open");
    h.run_steps(3);
    crate::new_layer_ui::testing::set(h.state_mut(), id, "name", json!("Ay")).expect("the name");
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("OK");
    h.run_steps(6);
    let names = |h: &Harness<'_, Box<PhotocraftApp>>| h.state().session.tools.presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&h), ["Bee", "Ay", "Ay", "Last"], "after the row selected");
    assert_eq!(h.state().session.tools.current_preset_occurrence, 0, "the key of the current preset is unchanged");
    assert!(h.state().ui.brushes_selection.is_none());
    // The browser's outline left the row that was right-clicked.
    let panel = crate::panel_docking::probe::group_rect(&h, "brushes").expect("the Brushes panel is drawn");
    let selected = |h: &Harness<'_, Box<PhotocraftApp>>, label: &str| {
        h.query_all(egui_kittest::kittest::by().label(label))
            .filter(|node| panel.contains(node.rect().center()))
            .map(|node| (node.rect().top(), node.accesskit_node().is_selected() == Some(true)))
            .collect::<Vec<_>>()
    };
    assert!(selected(&h, "Bee, 20 px").iter().all(|(_, on)| !on), "the row right-clicked is not outlined any more");
    let mut ays = selected(&h, "Ay, 20 px");
    ays.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(ays.iter().map(|(_, on)| *on).collect::<Vec<_>>(), [true, false], "the new Ay is, not the old one below it");
    // The next New goes after the one just made.
    let (group, before) = new_preset(&mut h);
    assert_eq!(group, "Kit");
    assert_eq!(before, "Ay", "after the preset just made, not after Bee");
    assert_eq!(h.state().session.tools.current_preset_index(), Some(2), "between the new Ay and the old one");
}
