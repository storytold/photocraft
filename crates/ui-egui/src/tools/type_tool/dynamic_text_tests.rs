//! The Dynamic Text toggle of the type task bar (#16203), the Type options bar's and the Properties check box are one
//! setting of the selected type layer.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::text::TextShape;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

const NAME: &str = "Dynamic Text";

fn show_properties(h: &mut Harness<'_, Box<PhotocraftApp>>, show: bool) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.properties", json!({"show": show})).unwrap();
    h.run_steps(3);
}

/// A selected type layer with `tool` in hand and the task bar shown. Properties, whose section header has the toggle's
/// name too, is hidden.
fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("type.create", json!({"text": "Dynamic text fits\nnow", "x": 40, "y": 40, "size": 24, "box": [40, 40, 200, 150]})).unwrap();
    app.ui.tool = tool;
    app.ui.panels.context_task_bar = true;
    let mut h = app_harness(app);
    show_properties(&mut h, false);
    h
}

fn dynamic(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    super::shown(h.state()).is_some()
}

/// Each toggle's state, from the left: with the Move tool only the task bar has one.
fn states(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<bool> {
    h.get_all_by_role_and_label(Role::Button, NAME).map(|n| n.accesskit_node().toggled() == Some(Toggled::True)).collect()
}

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, index: usize) {
    h.get_all_by_role_and_label(Role::Button, NAME).nth(index).unwrap().click();
    h.run_steps(3);
}

#[test]
fn the_task_bar_toggle_switches_the_layout_on_and_off() {
    let mut h = harness(Tool::Move);
    assert_eq!(states(&h), [false]);
    // Between the alignment buttons and the bar's last buttons.
    let x = |h: &Harness<'_, Box<PhotocraftApp>>, name: &str| h.get_all_by_label(name).map(|n| n.rect().center().x).fold(f32::NAN, f32::max);
    assert!(x(&h, "Right align text") < x(&h, NAME) && x(&h, NAME) < x(&h, "More text options"));
    click(&mut h, 0);
    assert!(dynamic(&h));
    assert_eq!(states(&h), [true]);
    click(&mut h, 0);
    assert!(!dynamic(&h));
    assert_eq!(states(&h), [false]);
}

#[test]
fn the_options_bar_and_the_task_bar_show_one_setting() {
    let mut h = harness(Tool::Type);
    assert_eq!(states(&h), [false, false]);
    click(&mut h, 0);
    assert_eq!((dynamic(&h), states(&h)), (true, vec![true, true]));
    click(&mut h, 1);
    assert_eq!((dynamic(&h), states(&h)), (false, vec![false, false]));
}

#[test]
fn the_toggle_is_greyed_without_one_editable_type_layer() {
    let mut h = harness(Tool::Type);
    let disabled = |h: &Harness<'_, Box<PhotocraftApp>>| h.get_all_by_role_and_label(Role::Button, NAME).all(|n| n.accesskit_node().is_disabled());
    assert!(!disabled(&h));
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.run_steps(3);
    assert!(disabled(&h), "a locked layer");
    h.state_mut().run("file.new", json!({"width": 100, "height": 100})).unwrap();
    h.run_steps(3);
    assert!(disabled(&h), "no type layer");
}

/// Typing in a Block layer refits it: the text grows, the box and the type sizes stay.
#[test]
fn text_typed_into_a_block_layer_stays_in_its_box() {
    let mut h = harness(Tool::Type);
    click(&mut h, 0);
    let (shape, runs) = {
        let app = h.state();
        let t = super::target_text(app).unwrap();
        (t.shape.clone(), t.runs.clone())
    };
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    let ed = h.state_mut().ui.text_edit.as_mut().unwrap();
    ed.anchor = ed.caret;
    h.run_steps(2);
    h.event(egui::Event::Text(" and then some".into()));
    h.run_steps(3);
    let app = h.state_mut();
    crate::type_tool::commit(app);
    let t = super::target_text(app).unwrap();
    assert_eq!(
        (t.text.as_str(), &t.shape, t.runs.len(), t.runs[0].style.size_pt),
        ("Dynamic text fits\nnow and then some", &shape, runs.len(), runs[0].style.size_pt)
    );
    let l = photocraft_text::shared().lock().unwrap().layout(t, 72.0);
    let TextShape::Box { height, .. } = shape else { panic!("{shape:?}") };
    assert!(!l.overflows(&t.text) && l.lines.iter().all(|i| i.baseline <= height + 0.5), "{:?}", l.lines);
}

/// The Properties control `label`, scrolled into view.
fn click_control(h: &mut Harness<'_, Box<PhotocraftApp>>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).scroll_to_me();
    h.run_steps(3);
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

#[test]
fn properties_sets_the_fit_and_the_spacing_of_a_block_layer() {
    let mut h = harness(Tool::Move);
    show_properties(&mut h, true);
    let fields = |h: &Harness<'_, Box<PhotocraftApp>>| ["Word spacing", "Line spacing"].map(|n| h.query_by_role_and_label(Role::SpinButton, n).is_some());
    assert_eq!(fields(&h), [false; 2]);
    click_control(&mut h, Role::CheckBox, "Dynamic fit");
    assert!(dynamic(&h));
    assert_eq!(fields(&h), [true; 2]);
    for (field, percent) in [("Word spacing", "200"), ("Line spacing", "50")] {
        click_control(&mut h, Role::SpinButton, field);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(egui::Event::Text(percent.into()));
        h.run_steps(1);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
    }
    let d = super::shown(h.state()).unwrap();
    assert_eq!((d.word_spacing, d.line_spacing), (2.0, 0.5));
    click_control(&mut h, Role::CheckBox, "Dynamic fit");
    assert!(!dynamic(&h));
}

/// Switched while text is edited, the layout is part of that edit: Cancel takes it back with the typing.
#[test]
fn cancel_takes_the_layout_back_with_the_typing() {
    let mut h = harness(Tool::Type);
    let ctx = h.ctx.clone();
    let before = super::target_text(h.state()).unwrap().text.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    h.event(egui::Event::Text("New".into()));
    h.run_steps(3);
    click(&mut h, 0);
    assert!(dynamic(&h));
    crate::type_tool::cancel(h.state_mut());
    h.run_steps(3);
    assert_eq!((dynamic(&h), super::target_text(h.state()).unwrap().text.as_str()), (false, before.as_str()));
}

#[test]
fn a_block_layer_put_on_a_path_can_be_switched_off() {
    let mut h = harness(Tool::Move);
    click(&mut h, 0);
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    let on_path = h.state_mut().session.edit("path", |doc, _| {
        if let photocraft_doc::LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content {
            t.shape = TextShape::Path { path: Default::default(), start: 0.0, end: None, flip: false, lower_half: false };
        }
        Ok(())
    });
    on_path.unwrap();
    h.run_steps(3);
    assert_eq!(states(&h), [true]);
    click(&mut h, 0);
    assert!(!dynamic(&h));
}
