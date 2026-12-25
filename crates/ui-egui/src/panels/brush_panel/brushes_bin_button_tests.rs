//! #27488: the bin at the end of the Brushes panel's footer deletes the highlighted preset, which is not always the
//! loaded one, and says so when it can't.

use craft::ui::patterns::presets::PresetView;
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn kit(name: &str) -> BrushPreset {
    BrushPreset { name: name.into(), brush: Default::default(), builtin: false, group: "Kit".into(), folder: Vec::new(), captures: Default::default() }
}

/// The Brushes panel in `view` over the group Kit with presets called `names`; none is current.
fn panel_over(view: PresetView, names: &[&str]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    *app.session.tools.presets = Arc::new(names.iter().map(|name| kit(name)).collect());
    app.session.tools.current_preset = None;
    app.ui.brushes_panel.view = view;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(400.0, 700.0)).with_step_dt(1.0 / 60.0).build_app(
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
    h
}

fn click_with(h: &mut H, at: egui::Pos2, button: PointerButton, modifiers: Modifiers) {
    h.hover_at(at);
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button, pressed: true, modifiers });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button, pressed: false, modifiers });
    h.run_steps(3);
}

/// The middles of the rows of `name`, top to bottom.
fn rows(h: &H, name: &str) -> Vec<egui::Pos2> {
    let mut at: Vec<egui::Pos2> = h.query_all_by_label(&format!("{name}, 20 px")).map(|n| n.rect().center()).collect();
    at.sort_by(|a, b| a.y.total_cmp(&b.y));
    at
}

fn click_row(h: &mut H, name: &str) {
    let at = rows(h, name)[0];
    click_with(h, at, PointerButton::Primary, Modifiers::NONE);
}

fn click_bin(h: &mut H) {
    let at = h.get_by_role_and_label(Role::Button, "Delete").rect().center();
    click_with(h, at, PointerButton::Primary, Modifiers::NONE);
}

fn names(h: &H) -> Vec<String> {
    h.state().session.tools.presets.iter().map(|p| p.name.clone()).collect()
}

/// The names of the highlighted rows.
fn highlighted(h: &H) -> Vec<String> {
    let rows = h.query_all(egui_kittest::kittest::by()).filter(|n| n.accesskit_node().is_selected() == Some(true));
    rows.filter_map(|n| n.accesskit_node().label()).filter_map(|label| label.strip_suffix(", 20 px").map(str::to_owned)).collect()
}

#[test]
fn the_bin_deletes_the_clicked_preset_and_keeps_the_others() {
    for view in [PresetView::List, PresetView::Grid] {
        let mut h = panel_over(view, &["Alpha", "Beta", "Gamma"]);
        click_row(&mut h, "Beta");
        assert_eq!(highlighted(&h), ["Beta"], "{view:?}");
        click_bin(&mut h);
        assert_eq!(names(&h), ["Alpha", "Gamma"], "{view:?}");
    }
}

#[test]
fn the_bin_deletes_the_highlighted_row_and_not_the_loaded_preset() {
    // Clicks with the command key (Gamma joins the selection, Alpha leaves it) and a right-click move the highlight
    // without loading the preset.
    for (button, modifiers) in [(PointerButton::Primary, Modifiers::COMMAND), (PointerButton::Secondary, Modifiers::NONE)] {
        let mut h = panel_over(PresetView::List, &["Alpha", "Beta", "Gamma"]);
        click_row(&mut h, "Alpha");
        let gamma = rows(&h, "Gamma")[0];
        click_with(&mut h, gamma, button, modifiers);
        if modifiers.command {
            let alpha = rows(&h, "Alpha")[0];
            click_with(&mut h, alpha, button, modifiers);
        }
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Alpha"), "{button:?}: Alpha stays loaded");
        assert_eq!(highlighted(&h), ["Gamma"], "{button:?}");
        click_bin(&mut h);
        assert_eq!(names(&h), ["Alpha", "Beta"], "{button:?}");
    }
}

#[test]
fn the_bin_deletes_nothing_and_says_why_when_no_row_is_highlighted() {
    let mut h = panel_over(PresetView::List, &["Alpha", "Beta"]);
    assert!(highlighted(&h).is_empty());
    click_bin(&mut h);
    assert_eq!(names(&h), ["Alpha", "Beta"]);
    assert_eq!(h.state().ui.status, "Select the brush to delete first.");
}

/// A brush selected in a group that was closed after it is not deleted unseen, and the message does not claim that nothing
/// is selected.
#[test]
fn the_bin_does_not_ask_to_select_a_brush_that_a_closed_group_hides() {
    for view in [PresetView::List, PresetView::Grid] {
        let mut h = panel_over(view, &["Alpha", "Beta"]);
        click_bin(&mut h);
        let none_selected = h.state().ui.status.clone();
        click_row(&mut h, "Beta");
        h.state_mut().ui.brushes_panel.toggled.insert(BrushKey::Folder { group: "Kit".into(), folder: Vec::new() });
        h.run_steps(4);
        assert!(rows(&h, "Beta").is_empty(), "{view:?}: the group is closed");
        h.state_mut().ui.status.clear();
        click_bin(&mut h);
        assert_eq!(names(&h), ["Alpha", "Beta"], "{view:?}");
        let said = h.state().ui.status.clone();
        assert!(!said.is_empty() && said != none_selected, "{view:?}: {said}");
    }
}

/// The picker's bin never names a preset, so asking to select one first would be wrong there.
#[test]
fn the_picker_does_not_ask_to_select_a_brush() {
    let mut h = panel_over(PresetView::List, &["Alpha", "Beta"]);
    click_row(&mut h, "Beta");
    let before = h.state().ui.status.clone();
    run_picks(h.state_mut(), vec![BrushPick::List(PresetEvent::Footer(PresetFooterEvent::Delete))], &[]);
    assert_eq!(h.state().ui.status, before);
    assert_eq!(names(&h), ["Alpha", "Beta"]);
}

#[test]
fn the_bin_leaves_the_loaded_preset_once_a_search_cleared_the_highlight() {
    let mut h = panel_over(PresetView::List, &["Alpha", "Beta"]);
    click_row(&mut h, "Beta");
    h.get_by_label("Search").click();
    h.run_steps(2);
    h.event(egui::Event::Text("a".into()));
    h.run_steps(4);
    assert!(highlighted(&h).is_empty(), "typing in the search clears the highlight");
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some("Beta"));
    click_bin(&mut h);
    assert_eq!(names(&h), ["Alpha", "Beta"]);
}

#[test]
fn a_second_press_of_the_bin_does_not_delete_another_preset() {
    let mut h = panel_over(PresetView::List, &["Alpha", "Beta", "Gamma"]);
    click_row(&mut h, "Beta");
    click_bin(&mut h);
    assert!(highlighted(&h).is_empty());
    click_bin(&mut h);
    assert_eq!(names(&h), ["Alpha", "Gamma"]);
}

#[test]
fn the_bin_deletes_the_highlighted_one_of_two_presets_with_the_same_name() {
    for row in [0, 1] {
        let mut h = panel_over(PresetView::List, &["Twin", "Beta", "Twin"]);
        let presets = std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets);
        presets[0].brush.angle = 10.0;
        presets[2].brush.angle = 20.0;
        h.run_steps(3);
        let at = rows(&h, "Twin")[row];
        click_with(&mut h, at, PointerButton::Primary, Modifiers::NONE);
        click_bin(&mut h);
        let left: Vec<(String, f32)> = h.state().session.tools.presets.iter().map(|p| (p.name.clone(), p.brush.angle)).collect();
        let twin = ("Twin".to_owned(), [20.0, 10.0][row]);
        assert_eq!(left.len(), 2, "row {row}: {left:?}");
        assert!(left.contains(&twin), "row {row}: the other Twin stays: {left:?}");
        // The Twin that is left takes the name's first row: it is deleted only if the panel highlights it.
        let shown = highlighted(&h);
        click_bin(&mut h);
        assert_eq!(names(&h).len(), if shown.is_empty() { 2 } else { 1 }, "row {row}: highlighted {shown:?}");
    }
}

/// A delete shifts the occurrences of the later presets with that name, which their keys name them by. The question
/// that several selected presets are deleted by (#27161) is answered in the whole app, which draws its dialogs.
#[test]
fn the_bin_deletes_each_selected_preset_of_several_with_the_same_name() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", serde_json::json!({"width": 200, "height": 150})).expect("a document");
    let mut presets: Vec<BrushPreset> = ["Twin", "Beta", "Twin", "Twin"].iter().map(|name| kit(name)).collect();
    for (at, angle) in [(0, 10.0), (2, 20.0), (3, 30.0)] {
        presets[at].brush.angle = angle;
    }
    *app.session.tools.presets = Arc::new(presets);
    app.session.tools.current_preset = None;
    app.ui.brushes_panel.view = PresetView::List;
    app.run("window.panel.brushes", serde_json::json!({})).expect("the Brushes panel shows");
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    h.run_steps(4);
    click_row(&mut h, "Twin");
    let second = rows(&h, "Twin")[1];
    click_with(&mut h, second, PointerButton::Primary, Modifiers::COMMAND);
    let panel = crate::panel_docking::probe::group_rect(&h, "brushes").expect("the Brushes panel is drawn");
    let bin =
        h.query_all_by_role_and_label(Role::Button, "Delete").map(|node| node.rect()).find(|rect| panel.contains(rect.center())).expect("the bin").center();
    click_with(&mut h, bin, PointerButton::Primary, Modifiers::NONE);
    crate::input::shortcut_dispatch::tests::tap(&mut h, egui::Key::Enter, Modifiers::NONE);
    let twins: Vec<f32> = h.state().session.tools.presets.iter().filter(|p| p.name == "Twin").map(|p| p.brush.angle).collect();
    assert_eq!(twins, [30.0], "the one that was not selected stays");
    assert_eq!(names(&h), ["Beta", "Twin"], "Beta, between two selected ones, stays");
}

#[test]
fn the_bin_deletes_the_preset_whose_name_ends_with_a_space_and_not_its_unpadded_namesake() {
    let mut h = panel_over(PresetView::List, &["Ink ", "Ink"]);
    click_row(&mut h, "Ink ");
    click_bin(&mut h);
    assert_eq!(names(&h), ["Ink"]);
}

#[test]
fn a_preset_that_comes_back_does_not_take_the_bin_from_the_highlighted_row() {
    let mut h = panel_over(PresetView::List, &["Alpha", "Beta"]);
    click_row(&mut h, "Alpha");
    let beta = rows(&h, "Beta")[0];
    click_with(&mut h, beta, PointerButton::Primary, Modifiers::COMMAND);
    h.state_mut().run("brush.presets.delete", serde_json::json!({"name": "Beta"})).unwrap();
    h.run_steps(4);
    assert_eq!(highlighted(&h), ["Alpha"], "the list highlights the loaded preset again");
    std::sync::Arc::make_mut(&mut *h.state_mut().session.tools.presets).push(kit("Beta"));
    h.run_steps(4);
    assert_eq!(highlighted(&h), ["Alpha"]);
    click_bin(&mut h);
    assert_eq!(names(&h), ["Beta"]);
}

#[test]
fn the_bin_asks_about_a_selected_group_and_leaves_the_loaded_preset() {
    let mut h = panel_over(PresetView::List, &["Alpha", "Beta"]);
    click_row(&mut h, "Alpha");
    let group = h.get_by_label("Kit, 2 presets").rect().center();
    click_with(&mut h, group, PointerButton::Primary, Modifiers::NONE);
    click_bin(&mut h);
    assert_eq!(names(&h), ["Alpha", "Beta"], "nothing is deleted without an answer");
    assert!(crate::dialogs::alerts::prompt_open(h.state()), "the group's own question is asked");
}
