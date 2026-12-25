//! #19544: actual options/Properties widgets and their existing dialog/preset callbacks.
use super::*;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::presets::PresetsExt;

type UiHarness = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":180,"height":100})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.run(cmds::CREATE, json!({"from":[20,50],"to":[150,65],"stops":[[0,"#224466"],[1,"#99b377"]]})).unwrap();
    app.session.presets_mut().gradients.clear();
    app.run("gradient.presets.new", json!({"group":"Authored History","name":"Authored History Preset","stops":[[0,"#853f5e"],[1,"#2d9eb1"]]})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    app
}

fn bar() -> UiHarness {
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 600.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn doc(h: &UiHarness) -> Arc<Document> {
    h.state().session.active().unwrap().doc.clone()
}
fn steps(h: &UiHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}
fn click(h: &mut UiHarness, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn restored_step(h: &mut UiHarness, before: Arc<Document>, past: usize, label: &str) {
    let after = doc(h);
    assert_ne!(before, after);
    assert_eq!(steps(h), past + 1, "one committed state");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some(label));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(doc(h), before);
    assert_eq!(h.state().session.active().unwrap().history.redo_label(), Some(label));
    h.state_mut().run("edit.redo", json!({})).unwrap();
    assert_eq!(doc(h), after);
    h.run_steps(3);
    assert_eq!(doc(h), after, "settling the controls adds no stale edit");
}

/// #32948: with a gradient layer active the bar sets up the next gradient only, whichever gradient mode is stored.
#[test]
fn options_bar_changes_leave_the_active_layer_and_set_up_the_next_gradient() {
    for classic in [false, true] {
        let mut h = bar();
        h.state_mut().ui.tool_options.gradient_classic = classic;
        h.run_steps(2);
        let before = doc(&h);
        let past = steps(&h);
        for control in ["Radial", "Reverse", "Dither"] {
            click(&mut h, control);
            assert_eq!(doc(&h), before, "{control}, Classic stored: {classic}");
            assert_eq!(steps(&h), past, "{control}: no history state, Classic stored: {classic}");
        }
        let app = h.state_mut();
        super::tool::draw_new_line(app, [20.0, 20.0], [150.0, 80.0]);
        let made = app.run(cmds::GET, json!({})).unwrap();
        assert_eq!((&made["style"], &made["reverse"], &made["dither"]), (&json!("radial"), &json!(true), &json!(false)), "{made}");

        // The bar now differs from the new layer. A redraw sends only the new line, so the layer keeps its own settings.
        app.ui.tool_options.gradient_style = "diamond".to_owned();
        app.ui.tool_options.gradient_reverse = false;
        app.ui.tool_options.gradient_dither = true;
        let (layer_before, past) = (doc(&h), steps(&h));
        let app = h.state_mut();
        crate::canvas::testing::press(app, [100.0, 10.0], egui::Modifiers::NONE);
        crate::canvas::testing::move_to(app, [80.0, 40.0], egui::Modifiers::NONE);
        crate::canvas::testing::move_to(app, [60.0, 90.0], egui::Modifiers::NONE);
        crate::canvas::testing::release(app, [60.0, 90.0], egui::Modifiers::NONE);
        let redrawn = app.run(cmds::GET, json!({})).unwrap();
        assert_eq!((&redrawn["style"], &redrawn["reverse"], &redrawn["dither"]), (&made["style"], &made["reverse"], &made["dither"]), "{redrawn}");
        assert_ne!(redrawn["from"], made["from"], "the redraw moved the line: {redrawn}");
        assert_ne!(doc(&h), layer_before);
        assert_eq!(steps(&h), past + 1, "the redraw is the only new history state, Classic stored: {classic}");
    }
}

#[test]
fn properties_radial_and_both_reverse_clicks_name_and_restore_the_edit() {
    // This existing fixture renders the very same Properties rows used by the selected layer.
    let mut h = super::editor_tests::editor(true);
    for (control, label) in [("Radial", "Change gradient style"), ("Reverse", "Gradient reverse on"), ("Reverse", "Gradient reverse off")] {
        let before = doc(&h);
        let past = steps(&h);
        click(&mut h, control);
        restored_step(&mut h, before, past, label);
    }
}

#[test]
fn properties_stop_selection_opacity_and_picker_confirmation_preserve_history_contracts() {
    let mut h = super::editor_tests::editor(true);
    let before = doc(&h);
    let past = steps(&h);
    h.get_all_by_role(Role::GraphicsObject)
        .find(|n| {
            let n = n.accesskit_node();
            n.label().is_some_and(|v| v.contains("40%")) || n.value().is_some_and(|v| v.contains("40%"))
        })
        .expect("the authored opacity stop")
        .click();
    h.run_steps(3);
    assert_eq!(doc(&h), before);
    assert_eq!(steps(&h), past, "selecting a stop is read-only");
    h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some("Opacity")).unwrap().click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("35".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    restored_step(&mut h, before, past, "Change opacity stop opacity");
    let before = doc(&h);
    let past = steps(&h);
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    super::edit_stop_color(h.state_mut(), layer, 0);
    let picker = crate::color_picker_ui::top(h.state()).unwrap();
    crate::color_picker_ui::testing::set_color(h.state_mut(), picker, "#41a078");
    assert_eq!(doc(&h), before);
    assert_eq!(steps(&h), past, "picker preview adds no history");
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    h.run_steps(3);
    restored_step(&mut h, before, past, "Change color stop color");
}

#[test]
fn gradients_panel_preset_click_has_its_canonical_label_and_exact_restore() {
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(900.0, 600.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::preset_browser::gradients_panel(app, ui), app);
    h.run_steps(4);
    let before = doc(&h);
    let past = steps(&h);
    click(&mut h, "Authored History Preset");
    restored_step(&mut h, before, past, "Change gradient preset");
}

#[test]
fn options_preset_menu_and_tool_only_choice_add_no_document_history() {
    let mut h = bar();
    let before = doc(&h);
    let past = steps(&h);
    click(&mut h, "Gradient presets");
    assert_eq!(doc(&h), before);
    assert_eq!(steps(&h), past, "opening the menu is read-only");
    click(&mut h, "Authored History Preset");
    assert_eq!(doc(&h), before);
    assert_eq!(steps(&h), past, "this picker explicitly selects the tool preset only");
}
