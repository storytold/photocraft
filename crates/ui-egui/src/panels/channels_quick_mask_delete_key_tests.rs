//! #28364: with the keyboard focus on the Quick Mask row of the Channels panel, Delete and Backspace do what they do with
//! the focus on the canvas, and never leave Quick Mask. An alpha row is still deleted, and the composite and colour rows
//! still take the key.

use egui::{Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{Queryable, by};
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::panels::QUICK_MASK;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The issue's document in the whole app: 200 x 100 px, a Background and "Layer 1" (active), a selection 50,25-150,75,
/// with the Channels panel in front.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("window.panel.channels", json!({"show": true})).unwrap();
    app
}

/// `app()` in Quick Mask with a white background colour, with a selection 0,0-60,100 made inside it or none.
fn quick_mask_app(selected: bool) -> H {
    let mut app = app();
    app.run(QUICK_MASK, json!({})).unwrap();
    app.run("tools.setColors", json!({"background": "#ffffff"})).unwrap();
    if selected {
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 100})).unwrap();
    }
    app_harness(app)
}

/// Clicks the name of the Channels panel's row `name`, which gives the list the keyboard focus.
fn click_row(h: &mut H, name: &str) {
    let panel = crate::panel_docking::probe::group_rect(h, "channels").expect("the Channels panel is drawn");
    let at = h
        .query_all(by().label(name))
        .map(|node| node.rect())
        .find(|rect| panel.contains(rect.center()))
        .unwrap_or_else(|| panic!("the Channels panel lists {name}"))
        .center();
    // An earlier click may have left the focus in the list.
    if let Some(id) = h.ctx.memory(|m| m.focused()) {
        h.ctx.memory_mut(|m| m.surrender_focus(id));
        h.run_steps(2);
    }
    assert_eq!(h.ctx.memory(|m| m.focused()), None, "nothing has the focus before the click");
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    let focused = h.ctx.memory(|m| m.focused());
    assert!(focused.is_some(), "the click on {name} gives the list the focus");
}

/// What the key leaves behind: the history states, the layers, the Quick Mask's values inside and outside the selection
/// made in it, and the selection.
#[derive(Debug, PartialEq)]
struct Outcome {
    history: Vec<String>,
    layers: Vec<String>,
    mask: Option<[f32; 2]>,
    selected: bool,
}

fn outcome(h: &H) -> Outcome {
    let st = h.state().session.active().unwrap();
    Outcome {
        history: st.history.entries().to_vec(),
        layers: st.doc.layers.iter().map(|layer| layer.name.clone()).collect(),
        mask: st.doc.quick_mask.as_ref().map(|q| [q.surface.sample_channel(10, 50, 0), q.surface.sample_channel(100, 50, 0)]),
        selected: st.doc.selection.is_some(),
    }
}

#[test]
fn the_delete_keys_on_the_quick_mask_row_do_what_they_do_on_the_canvas() {
    for (selected, key) in [(false, Key::Delete), (true, Key::Backspace)] {
        // The canvas first, then an undo, and the row in the same app.
        let mut h = quick_mask_app(selected);
        let before = outcome(&h);
        tap(&mut h, key, Modifiers::NONE);
        let expected = outcome(&h);
        assert_ne!(expected, before, "CONTROL: {key:?} on the canvas does something, selection: {selected}");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(2);
        let undone = outcome(&h);
        assert_eq!((undone.mask, undone.layers, undone.selected), (before.mask, before.layers, before.selected), "CONTROL: undone");

        click_row(&mut h, "Quick Mask");
        tap(&mut h, key, Modifiers::NONE);
        let on_row = outcome(&h);
        assert!(on_row.mask.is_some(), "{key:?} after a click on the row stays in Quick Mask, selection: {selected}");
        assert_eq!(on_row, expected, "{key:?} after a click on the row, selection: {selected}");
    }
}

#[test]
fn delete_on_the_quick_mask_row_clears_the_mask_inside_the_selection() {
    let mut h = quick_mask_app(true);
    let before = outcome(&h);
    click_row(&mut h, "Quick Mask");
    tap(&mut h, Key::Delete, Modifiers::NONE);
    let after = outcome(&h);
    assert_eq!(after.history.last().map(String::as_str), Some("Clear"));
    assert_eq!(after.layers, before.layers, "no layer goes");
    let (Some(before), Some(mask)) = (before.mask, after.mask) else { panic!("Delete left Quick Mask") };
    assert!(before[0] < 0.5 && mask[0] > 0.5, "the mask inside the selection takes the white background colour: {before:?} -> {mask:?}");
    assert_eq!(mask[1], before[1], "the mask outside it stays");
    assert!(after.selected, "the selection stays");
}

#[test]
fn delete_on_the_other_rows_works_as_before() {
    let mut app = app();
    for _ in 0..2 {
        app.run("channel.new", json!({})).unwrap();
    }
    let mut h = app_harness(app);
    for (key, alpha, left) in [(Key::Delete, "Alpha 2", 1), (Key::Backspace, "Alpha 1", 0)] {
        let channels = |h: &H| h.state().session.active().unwrap().doc.channels.len();
        for name in ["RGB", "Red"] {
            click_row(&mut h, name);
            let before = outcome(&h);
            tap(&mut h, key, Modifiers::NONE);
            assert_eq!(outcome(&h), before, "{key:?} on {name} does nothing");
            assert_eq!(channels(&h), left + 1, "{key:?} on {name} keeps the alpha channels");
        }
        click_row(&mut h, alpha);
        tap(&mut h, key, Modifiers::NONE);
        assert_eq!(channels(&h), left, "{key:?} deletes the alpha channel");
    }
}
