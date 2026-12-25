//! The Brushes panel's New puts the preset into the group selected by a click on its row, and after the current preset
//! once that is the selected row (#28236).

use craft::ui::patterns::presets::PresetView;
use egui::PointerButton;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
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
    *app.session.tools.presets =
        std::sync::Arc::new(vec![row("Alpha", "Kit"), row("Beta", "Kit"), row("Gamma", "More"), row("Delta", "More"), row("Last", "End")]);
    app.ui.brushes_panel.view = PresetView::List;
    app.run("window.panel.brushes", json!({})).expect("the Brushes panel shows");
    let mut h = app_harness(app);
    h.run_steps(4);
    click(&mut h, "Alpha, 20 px");
    assert_eq!(new_preset(&mut h), ("Kit".into(), "Alpha".into()), "after the preset picked");
    click(&mut h, "More");
    assert_eq!(new_preset(&mut h), ("More".into(), "Delta".into()), "into the group selected");
    let made = h.state().session.tools.current_preset.clone().expect("a current preset");
    assert_eq!(new_preset(&mut h), ("More".into(), made), "after the one just made");
}
