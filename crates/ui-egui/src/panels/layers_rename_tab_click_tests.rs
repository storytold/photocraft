//! #28439: a click on another tab of the Layers panel's group ends an open rename as a click on the canvas does: the
//! typed name is the layer's, in one history state. The real window, the real pointer and keys.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id};
use crate::panel_docking::{is_front, show_panel};

const OLD: &str = "Old name";
const NEW: &str = "New name";

/// The window over one document whose active layer is [`OLD`].
fn window() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": OLD})).unwrap();
    harness(s)
}

/// The window with `text` typed over the name in the open name field of the active layer.
fn typed(text: &str) -> H {
    type_over(window(), text)
}

fn type_over(mut h: H, text: &str) -> H {
    let id = layer_id(h.state(), OLD);
    h.state_mut().layers_rename = Some(id);
    h.run_steps(4);
    assert!(field_open(&h, OLD), "the name field is open");
    if !text.is_empty() {
        h.event(Event::Text(text.into()));
        h.run_steps(3);
        assert!(field_open(&h, text), "the text is typed in the field");
    }
    h
}

fn field_open(h: &H, value: &str) -> bool {
    h.query_all_by_role(Role::TextInput).any(|node| node.accesskit_node().value().as_deref() == Some(value))
}

/// A click on the tab named `tab`, its press and release in passes of their own.
fn click_tab(h: &mut H, tab: &str) {
    let at = h.get_by_role_and_label(Role::Tab, tab).rect().center();
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(6);
}

fn name(h: &H) -> String {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone()
}

fn states(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn a_click_on_the_channels_or_paths_tab_keeps_the_typed_name() {
    for (tab, panel) in [("Channels", "channels"), ("Paths", "paths")] {
        let mut h = typed(NEW);
        let before = states(&h);
        click_tab(&mut h, tab);
        assert!(is_front(h.state(), panel), "{tab}: the click shows its panel");
        assert_eq!(name(&h), NEW, "{tab}: the typed name is kept");
        assert_eq!(states(&h), before + 1, "{tab}: in one history state");

        // Back on Layers, the rename is over and nothing is applied twice.
        show_panel(h.state_mut(), "layers", Some(true)).unwrap();
        h.run_steps(6);
        assert!(!field_open(&h, NEW) && !field_open(&h, OLD), "{tab}: no name field is left open");
        assert_eq!((name(&h).as_str(), states(&h)), (NEW, before + 1), "{tab}: coming back changes nothing");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(name(&h), OLD, "{tab}: one undo brings the old name back");
    }
}

#[test]
fn a_tab_click_with_nothing_typed_adds_no_history_state() {
    let mut h = typed("");
    let before = states(&h);
    click_tab(&mut h, "Channels");
    assert_eq!((name(&h).as_str(), states(&h)), (OLD, before));
    show_panel(h.state_mut(), "layers", Some(true)).unwrap();
    h.run_steps(6);
    assert!(!field_open(&h, OLD), "the rename is over");
}

#[test]
fn escape_still_cancels_and_a_tab_click_after_it_renames_nothing() {
    let mut h = typed(NEW);
    let before = states(&h);
    h.key_press_modifiers(Modifiers::NONE, Key::Escape);
    h.run_steps(4);
    click_tab(&mut h, "Channels");
    assert_eq!((name(&h).as_str(), states(&h)), (OLD, before), "Escape puts the old name back for good");
}

#[test]
fn f7_while_renaming_keeps_the_typed_name_in_one_history_state() {
    let mut h = typed(NEW);
    let before = states(&h);
    h.key_press_modifiers(Modifiers::NONE, Key::F7);
    h.run_steps(6);
    assert!(!is_front(h.state(), "layers"), "F7 hides the panel");
    assert_eq!((name(&h).as_str(), states(&h)), (NEW, before + 1));
    show_panel(h.state_mut(), "layers", Some(true)).unwrap();
    h.run_steps(6);
    assert!(!field_open(&h, NEW) && !field_open(&h, OLD), "no name field is left open");
    assert_eq!((name(&h).as_str(), states(&h)), (NEW, before + 1), "coming back changes nothing");
}

#[test]
fn a_command_that_hides_layers_while_renaming_keeps_the_typed_name_in_one_history_state() {
    for command in [("window.toggle.layers", json!({"show": false})), ("window.panel.close", json!({"panel": "layers"}))] {
        let mut h = typed(NEW);
        let before = states(&h);
        let answer = h.state_mut().run(command.0, command.1).unwrap();
        assert!(!is_front(h.state(), "layers"), "{}: the change applies at once", command.0);
        assert_eq!(answer["layout"], json!(h.state().ui.docking.layout()), "{}: the answer holds it", command.0);
        h.run_steps(6);
        assert!(!is_front(h.state(), "layers"), "{}: the panel stays hidden", command.0);
        assert_eq!((name(&h).as_str(), states(&h)), (NEW, before + 1), "{}: the typed name is kept in one state", command.0);
        show_panel(h.state_mut(), "layers", Some(true)).unwrap();
        h.run_steps(6);
        assert!(!field_open(&h, NEW) && !field_open(&h, OLD), "{}: no name field is left open", command.0);
        assert_eq!((name(&h).as_str(), states(&h)), (NEW, before + 1), "{}: coming back changes nothing", command.0);
    }
}

#[test]
fn a_second_toggle_before_the_next_pass_shows_layers_again() {
    let mut h = typed(NEW);
    let before = states(&h);
    for shown in [false, true] {
        let answer = h.state_mut().run("window.toggle.layers", json!({})).unwrap();
        assert_eq!(answer["shown"], json!(shown));
    }
    h.run_steps(6);
    assert!(is_front(h.state(), "layers"));
    // The panel was never drawn hidden, so the rename is still open.
    assert!(field_open(&h, NEW));
    assert_eq!((name(&h).as_str(), states(&h)), (OLD, before));
}

#[test]
fn a_workspace_switch_that_hides_layers_while_renaming_keeps_the_typed_name() {
    let mut h = window();
    let first = h.state().workspaces.set.current.clone();
    show_panel(h.state_mut(), "channels", Some(true)).unwrap();
    let id = crate::workspace_ui::save(h.state_mut(), "Channels in front").unwrap();
    crate::workspace_ui::select(h.state_mut(), &first).unwrap();
    show_panel(h.state_mut(), "layers", Some(true)).unwrap();
    h.run_steps(4);
    let mut h = type_over(h, NEW);
    let before = states(&h);
    crate::workspace_ui::select(h.state_mut(), &id).unwrap();
    h.run_steps(6);
    assert!(!is_front(h.state(), "layers"), "the workspace shows Channels");
    assert_eq!((name(&h).as_str(), states(&h)), (NEW, before + 1));
}
