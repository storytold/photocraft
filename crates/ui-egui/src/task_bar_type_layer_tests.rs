//! The type layer's contextual task bar (#16754) through the real canvas, its widgets and the existing commands: it
//! shows for a selected type layer under any tool but Crop and while its text is edited, left-aligned under the
//! layer's bounds and inside the canvas, with the reference's members and More menu rows.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_doc::text::CharStyle;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with the type layer "PhotoCraft" (32 pt at 100,100) selected, viewed at 100 %, with `tool`.
fn harness(tool: Tool) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = app.run("type.create", json!({"text": "PhotoCraft", "size": 32, "x": 100, "y": 100})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = tool;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    view_at(&mut h, 1.0, [200.0, 150.0]);
    (h, LayerId(id))
}

fn view_at(h: &mut AppHarness, zoom: f32, center: [f32; 2]) {
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = zoom;
    v.center = center;
    v.clear_pending();
    h.run_steps(4);
}

/// The task bar's rect as `ui.inspect` reports it, if one shows.
fn bar(h: &mut AppHarness) -> Option<[f32; 4]> {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    serde_json::from_value(reply["result"]["taskBar"]["rect"].clone()).ok()
}

/// Whether this bar's Size field is on screen.
fn has_size_field(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::SpinButton, "Size").is_some()
}

/// The layer's bounds on screen, `[x0, y0, x1, y1]`.
fn layer_on_screen(h: &mut AppHarness, id: LayerId) -> [f32; 4] {
    let corners = super::text_anchor(h.state_mut(), id.0).expect("the type layer has bounds");
    let view = crate::canvas::testing::view(h.state()).unwrap();
    let points: Vec<egui::Pos2> = corners.iter().map(|p| view.to_screen(*p)).collect();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for p in &points {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    [x0, y0, x1, y1]
}

/// The style of the layer's first run.
fn style(h: &AppHarness, id: LayerId) -> CharStyle {
    let doc = &h.state().session.active().unwrap().doc;
    super::super::text_layer(doc, id).expect("a type layer").char_runs()[0].style.clone()
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Clicks the number field named `name`, selects its text, types `text` (empty: clears it) and presses Enter.
fn type_into(h: &mut AppHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    if text.is_empty() {
        h.key_press(Key::Backspace);
    } else {
        h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    }
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// The left edge on screen of the first widget named `label`.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

#[test]
fn bar_shows_left_aligned_under_a_selected_type_layer_with_any_tool_but_crop() {
    let (mut h, id) = harness(Tool::Move);
    assert!(has_size_field(&h), "a selected type layer shows the bar under the Move tool");
    let rect = bar(&mut h).expect("ui.inspect reports the bar");
    let layer = layer_on_screen(&mut h, id);
    assert!(rect[1] > layer[3], "below the layer: bar top {} vs layer bottom {}", rect[1], layer[3]);
    assert!(rect[1] - layer[3] < 40.0, "close under the layer: {}", rect[1] - layer[3]);
    assert!((rect[0] - layer[0]).abs() < 1.0, "left-aligned with the layer: bar left {} vs layer left {}", rect[0], layer[0]);

    // Other tools, the Type tool with no edit among them, show the same bar for the selected layer.
    for tool in [Tool::Brush, Tool::RectMarquee, Tool::Type] {
        h.state_mut().ui.tool = tool;
        h.run_steps(3);
        assert!(h.state().ui.text_edit.is_none(), "{tool:?}: no text edit");
        assert!(super::eligible(h.state()) && has_size_field(&h), "{tool:?}: the bar shows for the selected type layer");
    }
}

#[test]
fn bar_shows_while_the_layer_is_edited_at_the_same_place_without_commit_or_cancel() {
    let (mut h, id) = harness(Tool::Move);
    let selected = bar(&mut h).expect("the bar shows for the selected layer");
    h.state_mut().ui.tool = Tool::Type;
    let ctx = h.ctx.clone();
    crate::tools::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.text_edit.as_ref().map(|ed| ed.layer), Some(id.0), "the layer is being edited");
    assert!(has_size_field(&h), "the bar shows while editing");
    let editing = bar(&mut h).expect("ui.inspect reports the bar while editing");
    assert!((editing[0] - selected[0]).abs() < 1.0 && (editing[1] - selected[1]).abs() < 1.0, "the same place: {selected:?} vs {editing:?}");
    for name in ["Commit", "Cancel", "Commit any current edits", "Cancel any current edits"] {
        assert!(h.query_by_label(name).is_none(), "no {name} button in the bar");
    }
}

#[test]
fn bar_members_come_in_the_reference_order() {
    let (h, _) = harness(Tool::Move);
    let order = ["Font", "Size", "Set text color", "Left align text", "Center text", "Right align text", "More type options", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    assert!(h.query_by_label("Create warped text").is_none(), "Warp Text is not one of the reference's members");
}

#[test]
fn no_bar_with_the_crop_tool_two_layers_a_hidden_layer_or_the_toggle_off() {
    let (h, _) = harness(Tool::Crop);
    assert!(!super::eligible(h.state()) && !has_size_field(&h), "the Crop tool has its own bar");

    let (mut h, id) = harness(Tool::Move);
    let other = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": other, "mode": "add"})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    assert!(!super::eligible(h.state()) && !has_size_field(&h), "two layers selected: no bar");

    let (mut h, id) = harness(Tool::Move);
    h.state_mut()
        .session
        .edit("hide type layer", |doc, _| {
            doc.layer_mut(id).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
    h.run_steps(4);
    assert!(!super::eligible(h.state()) && !has_size_field(&h), "a hidden type layer is not on the canvas: no bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(4);
    assert!(!super::eligible(h.state()) && !has_size_field(&h) && bar(&mut h).is_none(), "Window > Contextual Task Bar off: no bar");
}

#[test]
fn bar_stays_inside_the_canvas_when_the_layer_leaves_the_view() {
    let (mut h, id) = harness(Tool::Move);
    view_at(&mut h, 8.0, [20.0, 20.0]);
    let canvas = h.state().last_canvas_rect;
    let layer = layer_on_screen(&mut h, id);
    assert!(layer[1] > canvas.max.y || layer[0] > canvas.max.x, "the layer is out of view: {layer:?} vs {canvas:?}");
    let rect = bar(&mut h).expect("the bar still shows");
    let shown = egui::Rect::from_min_max(egui::pos2(rect[0], rect[1]), egui::pos2(rect[2], rect[3]));
    assert!(canvas.contains_rect(shown), "the bar {shown:?} stays inside the canvas {canvas:?}");
}

#[test]
fn an_out_of_range_size_is_clamped_with_the_range_alert_in_one_step() {
    let (mut h, id) = harness(Tool::Move);
    let (before, steps) = (style(&h, id).size_pt, history(&h));
    type_into(&mut h, "Size", "5000");
    let after = style(&h, id).size_pt;
    assert!(after > before, "the size grows: {before} -> {after}");
    assert!((f64::from(after) - photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT).abs() < 0.01, "held at the largest size: {after}");
    assert!(h.state().dialog_open(), "the range alert opens");
    assert_eq!(history(&h), steps + 1, "one history step");

    let (mut h, id) = harness(Tool::Move);
    let steps = history(&h);
    type_into(&mut h, "Size", "0");
    let after = style(&h, id).size_pt;
    assert!(after > 0.0 && (f64::from(after) - photocraft_engine::type_cmds::TYPE_SIZE_MIN_PT).abs() < 0.01, "held at the smallest size: {after}");
    assert!(h.state().dialog_open(), "the range alert opens");
    assert_eq!(history(&h), steps + 1, "one history step");
}

/// The engine checks the layer's own size strictly, so a clamped entry must reach it inside the limits at any scale,
/// not just where the shown value divides back exactly.
#[test]
fn a_clamped_size_applies_on_a_scaled_layer_at_both_ends() {
    for scale in [0.3_f64, 0.7, 0.8, 0.9, 1.1, 2.0] {
        for (text, limit) in [("90000", photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT), ("0", photocraft_engine::type_cmds::TYPE_SIZE_MIN_PT)] {
            let (mut h, id) = harness(Tool::Move);
            h.state_mut().run("type.edit", json!({"layer": id.0, "transform": [scale, 0.0, 0.0, scale, 100.0, 100.0]})).unwrap();
            h.run_steps(4);
            let (before, steps) = (style(&h, id).size_pt, history(&h));
            type_into(&mut h, "Size", text);
            let after = style(&h, id).size_pt;
            assert!(after != before && (f64::from(after) - limit).abs() < 0.01, "{text} at {scale}: held at {limit}, was {before}, now {after}");
            assert_eq!(history(&h), steps + 1, "{text} at {scale}: one history step");
            assert!(h.state().dialog_open(), "{text} at {scale}: the range alert opens");
        }
    }
}

/// A layer scaled away from 1 shows a size the engine would refuse as a new layer's own; the size remembered for new
/// layers stays inside the engine's limits, while the layer takes the entry.
#[test]
fn a_size_on_a_scaled_layer_is_remembered_inside_the_limits() {
    use photocraft_engine::type_cmds::{TYPE_SIZE_MAX_PT, TYPE_SIZE_MIN_PT};
    for (scale, text) in [(2.0_f64, "2000"), (0.3, "0.05")] {
        let (mut h, id) = harness(Tool::Move);
        h.state_mut().run("type.edit", json!({"layer": id.0, "transform": [scale, 0.0, 0.0, scale, 100.0, 100.0]})).unwrap();
        h.run_steps(4);
        let before = style(&h, id).size_pt;
        type_into(&mut h, "Size", text);
        assert_ne!(style(&h, id).size_pt, before, "{text} at {scale}: the layer takes the entry");
        let remembered = f64::from(h.state().ui.tool_options.type_size);
        assert!((TYPE_SIZE_MIN_PT..=TYPE_SIZE_MAX_PT).contains(&remembered), "{text} at {scale}: remembered {remembered} is a size a new layer can have");
    }
}

/// A layer that refuses the size (Lock All) changes nothing, the size remembered for new layers included.
#[test]
fn a_refused_size_is_not_remembered() {
    let (mut h, id) = harness(Tool::Move);
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.run_steps(4);
    let (size, steps) = (style(&h, id).size_pt, history(&h));
    let (remembered, overrides) = (h.state().ui.tool_options.type_size, h.state().ui.type_size_overrides.clone());
    type_into(&mut h, "Size", "40");
    assert_eq!(style(&h, id).size_pt, size, "the locked layer keeps its size");
    assert_eq!(history(&h), steps, "no history step");
    assert_eq!(h.state().ui.tool_options.type_size, remembered, "the Type tool's size is unchanged");
    assert_eq!(h.state().ui.type_size_overrides, overrides, "no size choice is recorded");
}

/// An entry typed into Size and left unfinished ends with the bar: once the layer's size changed while the bar was
/// away, the bar shows the new size, not the old entry.
#[test]
fn an_unfinished_size_entry_ends_with_the_bar() {
    let (mut h, id) = harness(Tool::Move);
    h.get_by_role_and_label(Role::SpinButton, "Size").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, "Size").type_text("77");
    h.run_steps(2);
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(4);
    assert!(!has_size_field(&h), "the bar is away under the Crop tool");
    h.state_mut().run("type.setStyle", json!({"layer": id.0, "size": 50})).unwrap();
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(4);
    assert!((style(&h, id).size_pt - 50.0).abs() < 0.01, "the layer is 50 pt");
    let shown = h.get_by_role_and_label(Role::SpinButton, "Size").accesskit_node().numeric_value();
    assert!(shown.is_some_and(|v| (v - 50.0).abs() < 0.01), "the field shows the layer's size, not the old entry: {shown:?}");
}

/// A second type layer "Second", the same 32 pt as the first, below it; the first stays selected.
fn second_layer(h: &mut AppHarness) -> LayerId {
    let app = h.state_mut();
    let first = app.session.active().unwrap().selected_layers()[0];
    let id = app.run("type.create", json!({"text": "Second", "size": 32, "x": 100, "y": 200})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    h.run_steps(4);
    LayerId(id)
}

fn select(h: &mut AppHarness, id: LayerId) {
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.run_steps(4);
}

/// An entry typed into Size for one layer and left unfinished stays with that layer: another selected layer of the
/// same size does not take it on Enter, and back on the first layer the field shows its size, not the old entry.
#[test]
fn an_unfinished_size_entry_stays_with_its_layer() {
    let (mut h, first) = harness(Tool::Move);
    let second = second_layer(&mut h);
    h.get_by_role_and_label(Role::SpinButton, "Size").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, "Size").type_text("77");
    h.run_steps(2);
    select(&mut h, second);
    select(&mut h, first);
    let shown = h.get_by_role_and_label(Role::SpinButton, "Size").accesskit_node().numeric_value();
    assert!(shown.is_some_and(|v| (v - 32.0).abs() < 0.01), "back on the first layer the field shows its size: {shown:?}");

    h.get_by_role_and_label(Role::SpinButton, "Size").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, "Size").type_text("77");
    h.run_steps(2);
    select(&mut h, second);
    h.key_press(Key::Enter);
    h.run_steps(4);
    for id in [first, second] {
        assert!((style(&h, id).size_pt - 32.0).abs() < 0.01, "no layer takes the other layer's entry: {}", style(&h, id).size_pt);
    }
}

/// Leading and Tracking typed for one layer and left unfinished are dropped when the bar moves to another layer:
/// Enter there commits nothing to it.
#[test]
fn unfinished_more_options_entries_stay_with_their_layer() {
    for (name, text) in [("Leading", "48"), ("Tracking", "200")] {
        let (mut h, first) = harness(Tool::Move);
        let second = second_layer(&mut h);
        h.get_by_label("More type options").click();
        h.run_steps(4);
        let before = (style(&h, second).leading_pt, style(&h, second).tracking);
        h.get_by_role_and_label(Role::SpinButton, name).click();
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
        h.run_steps(2);
        select(&mut h, second);
        assert!(h.query_by_role_and_label(Role::SpinButton, name).is_some(), "{name}: the popover is still open");
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!((style(&h, second).leading_pt, style(&h, second).tracking), before, "{name}: the other layer is unchanged");
        assert_eq!(style(&h, first).leading_pt, None, "{name}: the first layer is unchanged");
    }
}

/// Reads one on/off style of a run.
type Flag = fn(&CharStyle) -> bool;

#[test]
fn more_type_options_toggles_and_fields_change_the_layer_one_step_each() {
    let (mut h, id) = harness(Tool::Move);
    h.get_by_label("More type options").click();
    h.run_steps(4);
    let checks: [(&str, Flag); 3] = [("Faux Bold", |s| s.faux_bold), ("Faux Italic", |s| s.faux_italic), ("Underline", |s| s.underline)];
    for (name, on) in checks {
        assert!(!on(&style(&h, id)), "{name} starts off");
        let steps = history(&h);
        h.get_by_label(name).click();
        h.run_steps(4);
        assert!(on(&style(&h, id)), "{name} turns on");
        assert_eq!(history(&h), steps + 1, "{name}: one history step");
    }

    assert_eq!(style(&h, id).leading_pt, None, "Leading starts at Auto");
    let steps = history(&h);
    type_into(&mut h, "Leading", "48");
    assert!(style(&h, id).leading_pt.is_some_and(|l| (l - 48.0).abs() < 0.01), "Leading is set: {:?}", style(&h, id).leading_pt);
    assert_eq!(history(&h), steps + 1, "Leading: one history step");
    type_into(&mut h, "Leading", "");
    assert_eq!(style(&h, id).leading_pt, None, "an emptied Leading is Auto again");

    let tracking = style(&h, id).tracking;
    type_into(&mut h, "Tracking", "200");
    assert!(style(&h, id).tracking > tracking, "Tracking grows: {tracking} -> {}", style(&h, id).tracking);
}

#[test]
fn more_menu_has_the_bar_rows_then_more_properties_which_shows_the_panel() {
    let (mut h, _) = harness(Tool::Move);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(2);
    assert!(!crate::panel_docking::is_front(h.state(), "properties"));
    h.get_by_label("More options").click();
    h.run_steps(4);
    let items: Vec<String> = [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role).filter_map(|n| n.accesskit_node().label()).collect::<Vec<_>>())
        .collect();
    for row in ["Hide bar", "Pin bar position", "Reset bar position", "More Properties"] {
        assert!(items.iter().any(|l| l == row), "a {row} row: {items:?}");
    }
    let before = history(&h);
    h.get_by_role_and_label(Role::MenuItem, "More Properties").click();
    h.run_steps(4);
    assert!(crate::panel_docking::is_front(h.state(), "properties"), "the row shows the Properties panel");
    assert_eq!(history(&h), before, "no document edit");
}
