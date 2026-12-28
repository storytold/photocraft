//! The type layer's contextual task bar through the real canvas, its widgets and the existing commands: it shows for a
//! selected type layer and while its text is edited, left-aligned under the layer and inside the canvas.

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
/// Reads one on/off style of a run.
type Flag = fn(&CharStyle) -> bool;

/// A 400 x 300 document with a selected type layer "PhotoCraft" (32 pt at 100,100), viewed at 100 %, with `tool`.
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

/// The task bar's rect as `ui.inspect` reports it, if it shows.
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
    let corners = super::super::text_anchor(h.state_mut(), id.0).expect("the type layer has bounds");
    let view = crate::canvas::testing::view(h.state()).unwrap();
    let points: Vec<_> = corners.iter().map(|p| view.to_screen(*p)).collect();
    let fold = |f: fn(f32, f32) -> f32, init: f32, pick: fn(&egui::Pos2) -> f32| points.iter().map(pick).fold(init, f);
    [
        fold(f32::min, f32::INFINITY, |p| p.x),
        fold(f32::min, f32::INFINITY, |p| p.y),
        fold(f32::max, f32::NEG_INFINITY, |p| p.x),
        fold(f32::max, f32::NEG_INFINITY, |p| p.y),
    ]
}

/// The style of the layer's first run.
fn style(h: &AppHarness, id: LayerId) -> CharStyle {
    let doc = &h.state().session.active().unwrap().doc;
    super::super::super::text_layer(doc, id).expect("a type layer").char_runs()[0].style.clone()
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The name of the newest history step.
fn last_step(h: &AppHarness) -> String {
    h.state().session.active().unwrap().history.entries().last().cloned().unwrap_or_default()
}

/// The labels of the open menu's rows, top to bottom.
fn menu_items(h: &AppHarness) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter_map(|n| Some((n.rect().min.y, n.accesskit_node().label()?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, label)| label).collect()
}

/// Clicks the number field named `name`, selects its text, types `text` and presses Enter.
fn type_into(h: &mut AppHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn bar_shows_for_a_selected_type_layer_left_aligned_under_its_bounds() {
    let (mut h, id) = harness(Tool::Move);
    assert!(has_size_field(&h), "a selected type layer shows the bar under the Move tool");
    let rect = bar(&mut h).expect("ui.inspect reports the bar");
    let layer = layer_on_screen(&mut h, id);
    assert!(rect[1] > layer[3], "below the layer: bar top {} vs layer bottom {}", rect[1], layer[3]);
    // The turning zone reaches 38 points out, further than the bar hangs (about 30 points). The two overlap: a press
    // from the bar's top edge down to 38 points, within the bar's width, is the bar's and does not turn the box. The
    // bar is the zone's lower limit; this checks only that the band of presses measured to turn it (15 to 20 points) is clear.
    assert!(rect[1] - layer[3] > 20.0, "clear of the presses that turn an edited paragraph box (#33075): {}", rect[1] - layer[3]);
    assert!(rect[1] - layer[3] < 40.0, "close under the layer: {}", rect[1] - layer[3]);
    assert!((rect[0] - layer[0]).abs() < 1.0, "left-aligned with the layer: bar left {} vs layer left {}", rect[0], layer[0]);
}

/// Area text hangs the bar from its path's bounds, but a path that encloses nothing (a saved document can hold one) lays
/// out as point text, so its bar stays with the text.
#[test]
fn an_area_path_that_encloses_nothing_keeps_the_bar_with_the_text() {
    use photocraft_doc::text::TextShape;
    use photocraft_doc::vector::{Path, Subpath};

    let (mut h, id) = harness(Tool::Move);
    // The anchor's corners in document pixels: `[left, top, right, bottom]`.
    let anchor = |h: &mut AppHarness| {
        let c = super::super::text_anchor(h.state_mut(), id.0).expect("the type layer has bounds");
        [c[0].x, c[0].y, c[2].x, c[2].y]
    };
    let set = |h: &mut AppHarness, path: Path| {
        h.state_mut()
            .session
            .edit("area", |doc, _| {
                if let photocraft_doc::LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content {
                    t.shape = TextShape::Area { path };
                }
                Ok(())
            })
            .unwrap();
        h.run_steps(3);
    };
    // An open path far from the text: nothing is enclosed, so the lines are the anchor.
    set(&mut h, Path::new(vec![Subpath::polyline(&[(300.0, 200.0), (380.0, 280.0), (300.0, 280.0)])]));
    let open = anchor(&mut h);
    assert!(open[2] < 300.0 && open[3] < 200.0, "the lines of the text, not the open path: {open:?}");
    // A closed path with a height and a width is the anchor. The path is in text space, so the layer's transform (a
    // translation to its position, 100,100) moves its bounds into document pixels.
    set(&mut h, Path::new(vec![Subpath::polygon(&[(300.0, 200.0), (380.0, 200.0), (380.0, 280.0), (300.0, 280.0)])]));
    let closed = anchor(&mut h);
    assert_eq!(closed, [400.0, 300.0, 480.0, 380.0], "the path's bounds, moved by the layer's transform");
}

#[test]
fn bar_shows_while_the_layer_is_edited_at_the_same_place() {
    let (mut h, id) = harness(Tool::Move);
    let selected = bar(&mut h).expect("the bar shows for the selected layer");
    h.state_mut().ui.tool = Tool::Type;
    let ctx = h.ctx.clone();
    crate::tools::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.text_edit.as_ref().map(|ed| ed.layer), Some(id.0), "the layer is being edited");
    assert!(has_size_field(&h), "the bar shows while editing");
    let editing = bar(&mut h).expect("ui.inspect reports the bar while editing");
    assert!((editing[0] - selected[0]).abs() < 1.0 && (editing[1] - selected[1]).abs() < 1.0, "the same anchor: {selected:?} vs {editing:?}");
    for name in ["Commit", "Cancel", "Commit any current edits", "Cancel any current edits"] {
        assert!(h.query_by_label(name).is_none(), "no {name} button in the bar");
    }
}

#[test]
fn no_bar_with_the_crop_tool_two_layers_selected_or_the_toggle_off() {
    let (h, _) = harness(Tool::Crop);
    assert!(!super::super::eligible(h.state()) && !has_size_field(&h), "the Crop tool has its own bar");

    let (mut h, id) = harness(Tool::Move);
    let other = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": other, "mode": "add"})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2);
    assert!(!super::super::eligible(h.state()) && !has_size_field(&h), "two layers selected: no bar");

    let (mut h, _) = harness(Tool::Move);
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(4);
    assert!(!super::super::eligible(h.state()) && !has_size_field(&h) && bar(&mut h).is_none(), "Window > Contextual Task Bar off: no bar");
}

#[test]
fn bar_stays_inside_the_canvas_when_the_layer_leaves_the_view() {
    let (mut h, id) = harness(Tool::Move);
    view_at(&mut h, 8.0, [20.0, 20.0]);
    let canvas = h.state().last_canvas_rect;
    let layer = layer_on_screen(&mut h, id);
    assert!(layer[3] > canvas.max.y || layer[0] > canvas.max.x, "the layer is out of view: {layer:?} vs {canvas:?}");
    let rect = bar(&mut h).expect("the bar still shows");
    let shown = egui::Rect::from_min_max(egui::pos2(rect[0], rect[1]), egui::pos2(rect[2], rect[3]));
    assert!(canvas.contains_rect(shown), "the bar {shown:?} stays inside the canvas {canvas:?}");
}

#[test]
fn dragging_size_previews_the_selected_layer_in_one_undo_step() {
    let (mut h, id) = harness(Tool::Move);
    let (before, steps) = (style(&h, id).size_pt, history(&h));
    super::drag_size(&mut h, |h| style(h, id).size_pt);
    assert_eq!(history(&h), steps + 1, "one step for the whole drag");
    assert!(h.state_mut().session.undo());
    assert_eq!(style(&h, id).size_pt, before);
}

#[test]
fn an_out_of_range_size_is_clamped_with_an_alert_in_one_step() {
    let (mut h, id) = harness(Tool::Move);
    let (before, steps) = (style(&h, id).size_pt, history(&h));
    type_into(&mut h, "Size", "5000");
    let after = style(&h, id).size_pt;
    assert!(after > before, "the size grows: {before} -> {after}");
    assert!((f64::from(after) - photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT).abs() < 0.01, "held at the largest size: {after}");
    assert!(h.state().dialog_open(), "the range alert opens");
    assert_eq!(history(&h), steps + 1, "one history step");
    assert_eq!(last_step(&h), "Set Character Style");
}

/// #25606: a size of 0 becomes the smallest size, 0.01 pt, with the alert that names the range.
#[test]
fn a_size_of_zero_becomes_a_hundredth_of_a_point_with_the_alert() {
    let (mut h, id) = harness(Tool::Move);
    let steps = history(&h);
    type_into(&mut h, "Size", "0");
    let after = style(&h, id).size_pt;
    assert!((after - 0.01).abs() < 1e-4, "raised to 0.01 pt: {after}");
    assert_eq!((history(&h), last_step(&h).as_str()), (steps + 1, "Set Character Style"), "one named history step");
    let dialogs = h.state().framework.dialogs.open_dialogs();
    let alerts: Vec<&str> = dialogs.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).collect();
    assert_eq!(alerts.len(), 1, "one alert: {alerts:?}");
    // The decimal mark follows the region, so only the digits are compared.
    assert!(alerts[0].contains("01 pt and 1") && alerts[0].ends_with("is required. Closest value inserted."), "{alerts:?}");
}

/// #25606: More Properties comes first in the bar's More menu, then the bar's own rows. It shows the Properties panel
/// and never hides it.
#[test]
fn the_more_menu_starts_with_more_properties_which_shows_the_panel() {
    let (mut h, _) = harness(Tool::Move);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(2);
    for pick in ["from closed", "already in front"] {
        h.get_by_label("More options").click();
        h.run_steps(4);
        assert_eq!(menu_items(&h), ["More Properties", "Hide bar", "Reset bar position", "Pin bar position"], "{pick}");
        h.get_by_role_and_label(Role::MenuItem, "More Properties").click();
        h.run_steps(4);
        assert!(crate::panel_docking::is_front(h.state(), "properties"), "{pick}: the Properties panel shows");
    }
}

#[test]
fn more_options_toggles_and_fields_change_the_layer() {
    let (mut h, id) = harness(Tool::Move);
    h.get_by_label("More text options").click();
    h.run_steps(4);
    let checks: [(&str, Flag); 3] = [("Faux Bold", |s| s.faux_bold), ("Faux Italic", |s| s.faux_italic), ("Underline", |s| s.underline)];
    for (name, on) in checks {
        assert!(!on(&style(&h, id)), "{name} starts off");
        let steps = history(&h);
        h.get_by_label(name).click();
        h.run_steps(4);
        assert!(on(&style(&h, id)), "{name} turns on");
        assert_eq!((history(&h), last_step(&h).as_str()), (steps + 1, "Set Character Style"), "{name}: one named history step");
    }

    assert_eq!(style(&h, id).leading_pt, None, "Leading starts at Auto");
    type_into(&mut h, "Leading", "48");
    assert!(style(&h, id).leading_pt.is_some_and(|l| (l - 48.0).abs() < 0.01), "Leading is set: {:?}", style(&h, id).leading_pt);

    let tracking = style(&h, id).tracking;
    type_into(&mut h, "Tracking", "200");
    assert_ne!(style(&h, id).tracking, tracking, "Tracking changes");
}
