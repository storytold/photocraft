//! #28386: Escape after a click on a Layers panel row goes to the canvas, and the layer selection stays. The click
//! gives the rows key focus, and a focused list answers Escape by clearing its selection.

use craft::layers::ui::tree::LayerPart;
use egui::{Event, Key, Modifiers, Pos2};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness, name_point, row, thumb};
use crate::state::Tool;

/// The real window on a Background, the layers A and B (B with a layer mask) and the group G, with the Move tool.
fn window() -> H {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("layer.new.group", json!({"name": "G"})).unwrap();
    let mut h = harness(s);
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    h
}

fn press_with(h: &mut H, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        h.step();
    }
    h.run_steps(3);
}

fn press(h: &mut H, key: Key) {
    press_with(h, key, Modifiers::NONE);
}

fn selected(h: &H) -> Vec<LayerId> {
    h.state().session.active().unwrap().selected_layers().to_vec()
}

fn names(h: &H) -> Vec<String> {
    let st = h.state().session.active().unwrap();
    st.selected_layers().iter().filter_map(|id| st.doc.layer(*id)).map(|l| l.name.clone()).collect()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// Two Escapes keep the selection `expected` and add no History step.
fn escapes_keep(h: &mut H, expected: &[&str], case: &str) {
    assert_eq!(names(h), expected, "{case}: the click selects");
    let n = steps(h);
    for nth in ["first", "second"] {
        press(h, Key::Escape);
        assert_eq!(names(h), expected, "{case}: the {nth} Escape keeps the selection");
    }
    assert_eq!(steps(h), n, "{case}: no History step");
}

#[test]
fn escape_after_a_row_click_keeps_the_layer_selected() {
    let mut h = window();
    for tool in [Tool::Move, Tool::Brush, Tool::RectMarquee, Tool::Type, Tool::Pen, Tool::Crop] {
        h.state_mut().ui.tool = tool;
        h.run_steps(2);
        for name in ["A", "G", "Background"] {
            let at = name_point(&h, name);
            click(&mut h, at, Modifiers::NONE);
            escapes_keep(&mut h, &[name], &format!("{tool:?}, {name}"));
            assert_eq!(h.state().ui.tool, tool, "the tool stays active");
        }
    }
    let at = thumb(&h, "A", LayerPart::Pixels).center();
    click(&mut h, at, Modifiers::NONE);
    escapes_keep(&mut h, &["A"], "layer thumbnail");
}

#[test]
fn escape_after_a_mask_thumbnail_click_keeps_the_mask_targeted() {
    let mut h = window();
    let at = thumb(&h, "B", LayerPart::LayerMask).center();
    click(&mut h, at, Modifiers::NONE);
    assert!(h.state().ui.mask_target, "the click targets the mask");
    escapes_keep(&mut h, &["B"], "mask thumbnail");
    assert!(h.state().ui.mask_target, "the mask stays targeted");
}

#[test]
fn escape_keeps_two_rows_picked_with_ctrl_click() {
    let mut h = window();
    let (a, b) = (name_point(&h, "A"), name_point(&h, "B"));
    click(&mut h, a, Modifiers::NONE);
    click(&mut h, b, Modifiers::COMMAND);
    let both = selected(&h);
    assert_eq!(both.len(), 2, "both rows are selected");
    for _ in 0..2 {
        press(&mut h, Key::Escape);
        assert_eq!(selected(&h), both);
    }
}

/// The key reaches the tool: Path Selection's Escape deselects the path's components and keeps the path drawn.
#[test]
fn escape_after_a_row_click_deselects_the_paths_anchors() {
    let mut h = window();
    let app = h.state_mut();
    let square = json!({"subpaths": [{"closed": true, "knots": [[100, 100], [200, 100], [200, 200], [100, 200]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    app.ui.tool = Tool::PathSelection;
    app.ui.selected_path = Some("Path 1".into());
    h.run_steps(3);
    let at = name_point(&h, "A");
    click(&mut h, at, Modifiers::NONE);
    let app = h.state_mut();
    app.ui.selected_path = Some("Path 1".into());
    crate::path_components::press(app, [200.0, 100.0], false);
    assert!(crate::path_components::selected(app).is_some(), "the path's component is selected");
    press(&mut h, Key::Escape);
    assert!(crate::path_components::selected(h.state()).is_none(), "Escape deselects the anchors");
    assert_eq!(h.state().ui.selected_path.as_deref(), Some("Path 1"), "the path stays drawn");
    assert_eq!(names(&h), ["A"], "the layer stays selected");
}

#[test]
fn escape_in_a_name_edit_cancels_only_the_edit() {
    let mut h = window();
    let at = name_point(&h, "A");
    click(&mut h, at, Modifiers::NONE);
    let id = selected(&h)[0];
    h.state_mut().layers_rename = Some(id);
    h.run_steps(4);
    assert!(h.ctx.text_edit_focused(), "the name edit is open");
    h.event(Event::Text("Typed".into()));
    h.run_steps(2);
    press(&mut h, Key::Escape);
    assert!(!h.ctx.text_edit_focused(), "Escape ends the edit");
    escapes_keep(&mut h, &["A"], "after a cancelled name edit");
}

/// A click on a row and an Escape that arrive in one input batch, with the canvas focused before.
#[test]
fn escape_in_the_same_batch_as_the_row_click_keeps_the_row_it_selects() {
    let mut h = window();
    let at = name_point(&h, "A");
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        let button = egui::PointerButton::Primary;
        h.input_mut().events.push(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
    }
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    }
    h.step();
    h.run_steps(12);
    escapes_keep(&mut h, &["A"], "one batch");
}

/// A key after a held Escape (F2 opens a name field, which would take the Escape as its cancel) waits behind it, in
/// order; a key before the first held one and other events go on.
#[test]
fn a_key_after_a_held_escape_does_not_overtake_it() {
    let key = |key, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let at = Pos2::new(5.0, 5.0);
    let events = vec![
        key(Key::F2, true),
        key(Key::Escape, true),
        key(Key::Escape, false),
        Event::PointerMoved(at),
        key(Key::F2, true),
        Event::Text("x".into()),
        key(Key::F2, false),
    ];
    let (held, rest) = super::split_held(events.clone(), false);
    let expected_held = vec![events[1].clone(), events[2].clone(), events[4].clone(), events[5].clone(), events[6].clone()];
    assert_eq!(held, expected_held, "the Escape and the keys after it, in order");
    assert_eq!(rest, vec![events[0].clone(), events[3].clone()], "the key before it and the pointer go on");
    let (held, rest) = super::split_held(vec![Event::PointerMoved(at), key(Key::F2, true)], true);
    assert_eq!((held.len(), rest.len()), (1, 1), "behind held keys every key waits");
}

#[test]
fn a_click_below_the_rows_still_deselects_all_layers() {
    let mut h = window();
    let at = name_point(&h, "A");
    click(&mut h, at, Modifiers::NONE);
    let last = row(&h, "Background");
    click(&mut h, Pos2::new(last.center().x, last.bottom() + 20.0), Modifiers::NONE);
    assert_eq!(names(&h), Vec::<String>::new());
    let n = steps(&h);
    press(&mut h, Key::Escape);
    assert_eq!((names(&h), steps(&h)), (Vec::new(), n), "Escape after that changes nothing");
}

/// Not measured, so unchanged: rows reached with Tab, here out of a name edit, keep their Escape. Tab on
/// the lowest layer selects the Background (#28444).
#[test]
fn escape_on_rows_reached_with_tab_still_clears_the_selection() {
    let mut h = window();
    let at = name_point(&h, "A");
    click(&mut h, at, Modifiers::NONE);
    let rows = h.ctx.memory(|m| m.focused());
    h.state_mut().layers_rename = Some(selected(&h)[0]);
    h.run_steps(4);
    assert!(h.ctx.text_edit_focused(), "the name edit is open");
    press(&mut h, Key::Tab);
    assert_eq!(h.ctx.memory(|m| m.focused()), rows, "Tab ends the edit on the rows");
    assert_eq!(names(&h), ["Background"], "Tab selects the Background below A");
    press(&mut h, Key::Escape);
    assert_eq!(names(&h), Vec::<String>::new());
}

/// F6 (Window > Color) and Ctrl+Tab (Next Document) move no focus: the clicked rows' keys still go to the tool.
#[test]
fn shortcuts_that_move_no_focus_leave_the_clicked_rows_keys_with_the_tool() {
    for (key, modifiers) in [(Key::F6, Modifiers::NONE), (Key::Tab, Modifiers::CTRL)] {
        let mut h = window();
        let at = name_point(&h, "A");
        click(&mut h, at, Modifiers::NONE);
        h.state_mut().run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
        h.run_steps(3);
        press_with(&mut h, key, modifiers);
        let n = steps(&h);
        press(&mut h, Key::ArrowUp);
        assert_eq!(names(&h), ["A"], "{key:?}: the arrow does not walk the rows");
        assert!(steps(&h) > n, "{key:?}: the arrow nudges the layer");
        escapes_keep(&mut h, &["A"], &format!("after {key:?}"));
    }
}
