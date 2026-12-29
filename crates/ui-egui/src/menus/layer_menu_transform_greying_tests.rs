//! #27896: an open transform box greys the Layer menu, whose commands would act on the layers from before the box.
//! Committing or cancelling the box brings it back. The Layers panel's double-click applies the box first instead.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply, handle};
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

const DUPLICATE: &str = "layer.duplicate";
const NAME: &str = "Boxed";

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn boxed() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 120, "height": 100})).unwrap();
    app.run("layer.new.layer", json!({"name": NAME})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 50})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let mut h = app_harness(app);
    open_box(&mut h);
    h
}

fn open_box(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform opens a box");
}

fn request(h: &mut AppHarness, method: &str, params: Value) -> Value {
    let (request, _reply) = ControlRequest::new(method, params);
    let ctx = h.ctx.clone();
    match handle(h.state_mut(), &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method} should reply immediately"),
    }
}

/// The Layer menu rows `ui.menu.list` reports enabled.
fn live_rows(h: &mut AppHarness) -> Vec<String> {
    let rows = request(h, "ui.menu.list", json!({}));
    let rows = rows["result"].as_array().unwrap();
    let live = rows.iter().filter(|row| row["path"][0] == "Layer" && row["enabled"] == true).map(|row| row["id"].as_str().unwrap().to_string());
    live.filter(|id| !id.is_empty()).collect() // separators have no id
}

fn steps(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

#[test]
fn an_open_box_greys_the_whole_layer_menu_until_it_ends() {
    let mut h = boxed();
    for end in [Key::Escape, Key::Enter] {
        assert_eq!(live_rows(&mut h), Vec::<String>::new(), "nothing in the Layer menu is live under the box");
        tap(&mut h, end, Modifiers::NONE);
        assert!(h.state().ui.transform.is_none(), "{end:?} ends the box");
        let live = live_rows(&mut h);
        for id in [DUPLICATE, "layer.new.layer", "layer.groupLayers"] {
            assert!(live.iter().any(|row| row == id), "{id} is live again after {end:?}");
        }
        if end == Key::Escape {
            open_box(&mut h);
        }
    }
}

#[test]
fn a_greyed_layer_command_leaves_the_box_and_the_document_alone() {
    let mut h = boxed();
    let before = steps(&h);
    // Params don't skip the refusal, nor does having no menu row (Stamp Visible).
    for click in [json!({"id": DUPLICATE}), json!({"id": DUPLICATE, "params": {"name": "Copy"}}), json!({"id": "layer.stampVisible"})] {
        let denied = request(&mut h, "ui.menu.invoke", click.clone());
        assert_eq!(denied["ok"], false, "{click}: {denied}");
        assert_eq!(denied["error"], crate::transform_tool::COMMIT_FIRST, "{click}");
        assert_eq!(steps(&h), before, "{click} adds no step");
    }
    // Layer › New › Layer Via Copy and Layer › Group Layers by their keys, and the Merge rows' Alt variants, Stamp Down
    // and Stamp Visible.
    let alt = Modifiers::COMMAND | Modifiers::ALT;
    for (key, modifiers) in [(Key::J, Modifiers::COMMAND), (Key::G, Modifiers::COMMAND), (Key::E, alt), (Key::E, alt | Modifiers::SHIFT)] {
        h.state_mut().ui.status_error = false;
        tap(&mut h, key, modifiers);
        assert!(h.state().ui.status_error, "{key:?} with {modifiers:?} says why it did nothing");
        assert_eq!(steps(&h), before, "{key:?} with {modifiers:?} adds no step");
    }
    assert!(h.state().ui.transform.is_some(), "the box stays open");
    assert!(!h.state().dialog_open(), "no dialog opens over the box");
    assert_eq!(steps(&h), before, "the document has no new step");
}

/// #4821: the double-click is not a menu item. It applies the box, then opens Layer Style.
#[test]
fn a_double_click_on_the_layer_thumbnail_still_applies_the_box() {
    use craft::layers::ui::tree::LayerPart;

    let mut h = boxed();
    let thumbnail = crate::layers_panel_nodes::thumb(&h, NAME, LayerPart::Pixels).center();
    for _ in 0..2 {
        crate::layers_panel_nodes::click(&mut h, thumbnail, Modifiers::NONE);
    }
    assert!(h.state().ui.transform.is_none(), "the box is applied");
    assert!(h.state().dialog_open(), "Layer Style opens");
}
