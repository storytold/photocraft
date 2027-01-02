//! A gradient fill layer's contextual task bar through the real canvas, its widgets and the gradient commands.

use craft::behavior::kurbo::Point;
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{Fill, GradientStyle, LayerContent, LayerId};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::panels::preset_panels::new_gradient_preset;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const WINDOW: egui::Vec2 = egui::vec2(1200.0, 900.0);
/// The gap from the gradient control's lowest point to the bar's top edge: about 30 px, as measured in the reference.
const REFERENCE_GAP: std::ops::RangeInclusive<f32> = 25.0..=35.0;

/// An app with an 800 x 600 document whose empty pixel layer was made a red to blue Gradient Fill layer by a Gradient drag
/// from `from` to `to`, selected, with `tool`.
fn app_with(tool: Tool, from: [f32; 2], to: [f32; 2]) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
    let id = app.run("gradient.fill.create", json!({"from": from, "to": to})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = tool;
    (app, LayerId(id))
}

/// The canvas of [`app_with`]'s app at 100 %, without the rest of the window: a dialog opens but is not drawn.
fn harness_with(tool: Tool, from: [f32; 2], to: [f32; 2]) -> (AppHarness, LayerId) {
    let (app, id) = app_with(tool, from, to);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(WINDOW).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [400.0, 300.0];
    v.clear_pending();
    h.run_steps(4);
    (h, id)
}

fn harness(tool: Tool) -> (AppHarness, LayerId) {
    harness_with(tool, [200.0, 300.0], [600.0, 300.0])
}

fn bar(h: &AppHarness) -> Option<[f32; 4]> {
    crate::tools::gradient_task_bar::shown_rect(h.state(), &h.ctx)
}

/// `ui.inspect`'s `taskBar`, through the control channel.
fn inspect_task_bar(h: &mut AppHarness) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    reply["result"]["taskBar"].clone()
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn fill(h: &AppHarness, id: LayerId) -> Fill {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Fill(f @ Fill::Gradient { .. }) => f.clone(),
        other => panic!("not a gradient fill: {other:?}"),
    }
}

/// The fill's layout: style, angle, scale and offset.
fn layout(f: &Fill) -> (GradientStyle, f32, f32, (f32, f32)) {
    let Fill::Gradient { style, angle, scale, offset, .. } = f else { panic!("a gradient") };
    (*style, *angle, *scale, *offset)
}

fn screen(h: &AppHarness, x: f64, y: f64) -> egui::Pos2 {
    crate::canvas::testing::view(h.state()).unwrap().to_screen(Point::new(x, y))
}

/// The left edge of the widget named `label` on screen.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

/// A pointer click on the middle of the widget named `label`.
fn click_at(h: &mut AppHarness, label: &str) {
    let at = h.get_by_label(label).rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Picks `style` from the bar's style select.
fn pick_style(h: &mut AppHarness, style: &str) {
    h.get_by_label("Gradient style").click();
    h.run_steps(3);
    h.get_by_label(style).click();
    h.run_steps(4);
}

#[test]
fn the_bar_shows_for_the_gradient_move_and_brush_tools_and_inspect_reports_it() {
    for tool in [Tool::Gradient, Tool::Move, Tool::Brush] {
        let (mut h, _) = harness(tool);
        let rect = bar(&h).unwrap_or_else(|| panic!("{tool:?}: a selected gradient fill layer shows the bar"));
        let inspected = inspect_task_bar(&mut h);
        assert_eq!((inspected["visible"].as_bool(), inspected["rect"].clone()), (Some(true), json!(rect)), "{tool:?}: ui.inspect reports the bar");
    }
}

#[test]
fn the_controls_come_in_the_reference_order() {
    let (h, _) = harness(Tool::Gradient);
    let order = ["Gradient preset", "Gradient presets", "Gradient style", "Reverse", "Properties", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
}

#[test]
fn no_bar_for_a_hidden_lock_all_or_mask_targeted_fill_layer_a_pixel_layer_crop_or_the_bar_off() {
    let (mut h, id) = harness(Tool::Gradient);
    h.state_mut().run("layer.hideLayers", json!({"layer": id.0})).unwrap();
    h.run_steps(3);
    assert!(bar(&h).is_none(), "a hidden fill layer: no bar");

    let (mut h, _) = harness(Tool::Gradient);
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.run_steps(3);
    assert!(bar(&h).is_none(), "Lock All: no bar");

    let (mut h, id) = harness(Tool::Gradient);
    assert!(h.state().session.active().unwrap().doc.layer(id).unwrap().mask.is_some(), "the fill layer has its default mask");
    h.state_mut().ui.mask_target = true;
    h.run_steps(3);
    assert!(bar(&h).is_none(), "the mask targeted: no bar");

    let (mut h, _) = harness(Tool::Gradient);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(3);
    assert!(bar(&h).is_none(), "a pixel layer is not this bar's");

    let (mut h, _) = harness(Tool::Crop);
    h.run_steps(2);
    assert!(bar(&h).is_none(), "the Crop tool has its own bar");

    let (mut h, _) = harness(Tool::Gradient);
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(3);
    assert!(bar(&h).is_none(), "Window > Contextual Task Bar off: no bar");
}

#[test]
fn the_bar_hangs_centred_close_under_the_gradient_line() {
    for (from, to) in [([200.0, 300.0], [600.0, 300.0]), ([300.0, 200.0], [500.0, 300.0])] {
        let (h, _) = harness_with(Tool::Gradient, from, to);
        let rect = bar(&h).expect("the bar shows");
        let (a, b) = (screen(&h, from[0].into(), from[1].into()), screen(&h, to[0].into(), to[1].into()));
        let (mid, lowest) = ((a.x + b.x) / 2.0, a.y.max(b.y));
        let centre = (rect[0] + rect[2]) / 2.0;
        assert!((centre - mid).abs() < 2.0, "{from:?}-{to:?}: centred on the line: bar centre {centre} vs line middle {mid}");
        let gap = rect[1] - lowest;
        assert!(REFERENCE_GAP.contains(&gap), "{from:?}-{to:?}: about 30 px under the line: {gap}");
    }
}

#[test]
fn radial_hangs_the_bar_under_the_circle_kept_inside_the_view() {
    let (mut h, _) = harness(Tool::Gradient);
    pick_style(&mut h, "Radial");
    h.run_steps(3);
    let rect = bar(&h).expect("the bar shows");
    // A circle of radius 400 round (200, 300) runs past the view's bottom: the bar is raised to stay inside the window,
    // over the circle's lower part, and stays below the centre rather than flipping above the control.
    let circle_bottom = screen(&h, 200.0, 700.0).y;
    assert!(rect[3] <= WINDOW.y && rect[1] < circle_bottom, "kept inside the view: {rect:?}, circle bottom {circle_bottom}");
    assert!(rect[1] > screen(&h, 200.0, 300.0).y, "below the centre: {rect:?}");

    // A smaller circle that fits: the bar hangs below it, centred on its centre.
    let (mut h, _) = harness_with(Tool::Gradient, [400.0, 200.0], [500.0, 200.0]);
    pick_style(&mut h, "Radial");
    h.run_steps(3);
    let rect = bar(&h).expect("the bar shows");
    let (centre, bottom) = (screen(&h, 400.0, 200.0), screen(&h, 400.0, 300.0).y);
    assert!(REFERENCE_GAP.contains(&(rect[1] - bottom)), "about 30 px under the circle's bottom {bottom}: {rect:?}");
    assert!(((rect[0] + rect[2]) / 2.0 - centre.x).abs() < 2.0, "centred on the circle's centre {}: {rect:?}", centre.x);
}

#[test]
fn without_the_line_the_bar_stays_where_it_was() {
    let (mut h, id) = harness(Tool::Gradient);
    let before = bar(&h).expect("the bar shows");
    h.state_mut().ui.tool = Tool::Move;
    h.run_steps(3);
    assert_eq!(bar(&h), Some(before), "switching to Move keeps the bar's place");
    // An edit made with no line on the canvas leaves the bar where it was.
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "from": [100.0, 100.0], "to": [300.0, 100.0]})).unwrap();
    h.run_steps(3);
    assert_eq!(bar(&h), Some(before), "the bar stays while the line is off the canvas");
    // Back on the Gradient tool, the bar follows the line again.
    h.state_mut().ui.tool = Tool::Gradient;
    h.run_steps(3);
    let after = bar(&h).expect("the bar shows");
    assert!(after[1] < before[1], "the bar follows the moved line up: {after:?} vs {before:?}");
}

#[test]
fn a_preset_click_changes_the_stops_in_one_step_and_keeps_the_layout_and_the_picker() {
    let (mut h, id) = harness(Tool::Gradient);
    let before_fill = fill(&h, id);
    let selected_before = h.state().ui.presets_ui.selected.get("gradients").cloned();
    h.get_by_label("Gradient presets").click();
    h.run_steps(3);
    let before = history(&h);
    click_at(&mut h, "Black, White");
    assert_eq!(history(&h), before + 1, "one history step");
    let after_fill = fill(&h, id);
    let (Fill::Gradient { stops: a, .. }, Fill::Gradient { stops: b, .. }) = (&before_fill, &after_fill) else { panic!("a gradient fill") };
    assert_ne!(a, b, "the stops changed");
    let grey = |c: &photocraft_doc::Color, v: f32| c.to_rgb().iter().all(|ch| (ch - v).abs() < 1e-3);
    assert!(b.first().is_some_and(|(_, c)| grey(c, 0.0)) && b.last().is_some_and(|(_, c)| grey(c, 1.0)), "black to white now");
    assert_eq!(layout(&after_fill), layout(&before_fill), "style, angle, scale and offset stay");
    assert!(h.query_by_label("Foreground to Transparent").is_some(), "the picker stays open");
    assert_eq!(h.state().ui.presets_ui.selected.get("gradients").cloned(), selected_before, "the Gradients panel's selection stays");

    // A preset with transparency brings its opacity stops.
    click_at(&mut h, "Foreground to Transparent");
    let Fill::Gradient { opacity_stops, .. } = fill(&h, id) else { panic!("a gradient fill") };
    assert!(opacity_stops.iter().any(|(_, a)| *a < 0.5), "the opacity stops follow the preset: {opacity_stops:?}");
}

/// #32956: the preset picked in the bar is noted for the layer, so the next preset step starts from it, also where
/// "Foreground to Background" and "Black, White" look the same.
#[test]
fn a_preset_click_is_the_preset_the_next_preset_step_starts_from() {
    let (mut h, _) = harness(Tool::Gradient);
    h.get_by_label("Gradient presets").click();
    h.run_steps(3);
    click_at(&mut h, "Black, White");
    let names: Vec<String> = h.state().session.presets().gradients.iter().flat_map(|g| g.all_items()).map(|g| g.name.clone()).collect();
    let twin = names.iter().position(|n| n == "Black, White").unwrap();
    let step = h.state_mut().run("gradient.fill.nextPreset", json!({})).unwrap();
    assert_eq!(step["preset"], json!(names[twin + 1]));
}

#[test]
fn the_style_select_and_reverse_each_add_one_step_and_keep_the_rest() {
    let (mut h, id) = harness(Tool::Gradient);
    let before_fill = fill(&h, id);
    let before = history(&h);
    pick_style(&mut h, "Radial");
    assert_eq!(history(&h), before + 1, "one history step for the style");
    let after_fill = fill(&h, id);
    let (Fill::Gradient { stops: a, reverse: ra, .. }, Fill::Gradient { stops: b, style, reverse: rb, .. }) = (&before_fill, &after_fill) else {
        panic!("a gradient fill")
    };
    assert_eq!((*style, b, rb), (GradientStyle::Radial, a, ra), "the style changed; stops and Reverse stay");
    let handles = |f: &Fill| photocraft_compose::gradient_fill::fill_handles(f, photocraft_geom::Rect::new(0, 0, 800, 600)).unwrap().0;
    let (s0, s1) = (handles(&before_fill), handles(&after_fill));
    assert!((s0[0] - s1[0]).abs() < 0.5 && (s0[1] - s1[1]).abs() < 0.5, "the start becomes the centre: {s0:?} vs {s1:?}");

    let before = history(&h);
    h.get_by_label("Reverse").click();
    h.run_steps(4);
    assert_eq!(history(&h), before + 1, "one history step for Reverse");
    let reversed = fill(&h, id);
    let Fill::Gradient { reverse, stops, .. } = &reversed else { panic!("a gradient fill") };
    assert!(*reverse, "Reverse is on");
    assert_eq!((stops, layout(&reversed)), (b, layout(&after_fill)), "the stops are not reordered and the layout stays");
    h.get_by_label("Reverse").click();
    h.run_steps(4);
    assert_eq!(history(&h), before + 2);
    assert!(matches!(fill(&h, id), Fill::Gradient { reverse: false, .. }), "a second click turns it off");
}

#[test]
fn properties_shows_the_properties_panel_without_a_history_step() {
    let (mut h, _) = harness(Tool::Gradient);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.properties", json!({"show": false})).unwrap();
    h.run_steps(2);
    assert!(!crate::panels::panel_docking::is_shown(h.state(), "properties"));
    let before = history(&h);
    h.get_by_label("Properties").click();
    h.run_steps(4);
    assert!(crate::panels::panel_docking::is_shown(h.state(), "properties"), "the Properties panel shows");
    assert_eq!(history(&h), before, "no history step");
}

fn preset_count(h: &AppHarness) -> usize {
    h.state().session.presets().gradients.iter().map(|group| group.items.len()).sum()
}

/// The open Gradient Name dialog.
fn name_dialog(h: &AppHarness) -> Option<DialogId> {
    let dialogs = &h.state().framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(new_gradient_preset::owns)))
}

/// Presses the open picker's New button; the name its dialog starts with.
fn press_new(h: &mut AppHarness) -> (DialogId, String) {
    h.get_by_label("New Gradient Preset…").click();
    h.run_steps(4);
    let id = name_dialog(h).expect("New opens the name dialog");
    let name = crate::new_layer_ui::testing::fields(h.state(), id).text("name").expect("a Name field").to_owned();
    (id, name)
}

#[test]
fn the_pickers_new_button_makes_a_preset_of_the_layers_own_colours() {
    use photocraft_engine::presets::gradients::StopColor;
    // The whole window, which draws the dialog. The Move tool's options bar has no gradient controls of its own.
    let mut h = crate::shortcut_dispatch::tests::app_harness(app_with(Tool::Move, [200.0, 300.0], [600.0, 300.0]).0);
    let before = preset_count(&h);
    h.get_by_label("Gradient presets").click();
    h.run_steps(3);
    press_new(&mut h);
    // The pre-filled name is selected: typing replaces it, and Enter is OK.
    h.event(egui::Event::Text("Mine".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(name_dialog(&h).is_none(), "OK closes the dialog");
    assert_eq!(preset_count(&h), before + 1, "one new preset");
    let presets = &h.state().session.presets().gradients;
    let added = presets.iter().flat_map(|group| &group.items).find(|preset| preset.name == "Mine").expect("the preset under the typed name");
    // The layer's red and blue as they are, not stops that follow the foreground and background colours.
    let colors: Vec<StopColor> = added.stops.iter().map(|(_, c)| *c).collect();
    assert!(colors.iter().all(|c| matches!(c, StopColor::Rgb(_))), "plain colours: {colors:?}");
    assert!(matches!(colors.first(), Some(StopColor::Rgb(rgb)) if rgb[0] > 0.9 && rgb[2] < 0.1), "starts red: {colors:?}");
    assert!(matches!(colors.last(), Some(StopColor::Rgb(rgb)) if rgb[2] > 0.9 && rgb[0] < 0.1), "ends blue: {colors:?}");
    // The new preset is the ringed one: the next name starts from it.
    assert_eq!(press_new(&mut h).1, "Mine", "the picker is back with the new preset ringed");
}

#[test]
fn cancel_on_the_pickers_new_name_dialog_adds_no_preset_and_no_history_step() {
    let (mut h, _) = harness(Tool::Gradient);
    h.get_by_label("Gradient presets").click();
    h.run_steps(3);
    click_at(&mut h, "Black, White");
    let (before, steps) = (preset_count(&h), history(&h));
    let (dialog, name) = press_new(&mut h);
    assert_eq!(name, "Black, White", "the current gradient's name is filled in");
    assert_eq!(preset_count(&h), before, "nothing is added while the dialog is open");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    assert!(name_dialog(&h).is_none(), "Cancel closes the dialog");
    assert_eq!((preset_count(&h), history(&h)), (before, steps), "Cancel adds no preset and no history step");
}

/// The single shapes of `shape`, out of its groups.
fn flatten<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten(shape, out)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| flatten(&clipped.shape, out)),
        single => out.push(single),
    }
}

/// Reverse has no "on" look: its state is in the swatch and on the canvas, and in the accessibility tree.
#[test]
fn reverse_is_drawn_the_same_on_and_off_and_reports_its_state() {
    let (mut h, id) = harness(Tool::Gradient);
    let look = |h: &AppHarness| {
        let button = h.get_by_label("Reverse");
        let (rect, on) = (button.rect(), button.accesskit_node().toggled());
        let mut shapes = Vec::new();
        h.output().shapes.iter().for_each(|clipped| flatten(&clipped.shape, &mut shapes));
        let drawn: Vec<String> = shapes
            .into_iter()
            .filter(|shape| {
                let bounds = shape.visual_bounding_rect();
                bounds.is_positive() && rect.expand(2.0).contains_rect(bounds)
            })
            .map(|shape| format!("{shape:?}"))
            .collect();
        (drawn, on)
    };
    let (off, state) = look(&h);
    assert!(!off.is_empty(), "the button is drawn");
    assert_eq!(state, Some(Toggled::False));
    h.state_mut().run("gradient.fill.set", json!({"layer": id.0, "reverse": true})).unwrap();
    h.run_steps(4);
    let (on, state) = look(&h);
    assert_eq!(state, Some(Toggled::True), "the state stays in the accessibility tree");
    assert_eq!(on, off, "the button looks the same");
}

/// A legacy gradient lives in a subgroup, so its picker row key is qualified; picking it in a fill layer's picker
/// applies that subgroup's gradient (#23542), as the Gradient tool's picker does.
#[test]
fn a_legacy_subgroup_gradient_picked_for_a_fill_layer_applies_its_stops() {
    let (mut h, id) = harness(Tool::Gradient);
    // The legacy group alone, so the picker opens it first.
    h.state_mut().session.presets_mut().gradients.clear();
    h.state_mut().run("gradient.presets.appendLegacy", json!({})).unwrap();
    h.run_steps(3);
    let before = fill(&h, id);
    h.get_by_label("Gradient presets").click();
    h.run_steps(3);
    let spectrums = h.query_all_by_label("Spectrums").next().expect("the Spectrums subgroup row").rect().center();
    h.event(egui::Event::PointerMoved(spectrums));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: spectrums, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    let history_before = history(&h);
    click_at(&mut h, "Warm Spectrum");
    assert_eq!(history(&h), history_before + 1, "the pick is one history step");
    let (Fill::Gradient { stops: a, .. }, Fill::Gradient { stops: b, .. }) = (&before, &fill(&h, id)) else { panic!("a gradient fill") };
    assert_ne!(a, b, "the legacy gradient's stops replaced the red to blue ones");

    // New takes the ringed legacy gradient's bare name for the new preset; the legacy one keeps its own.
    let (dialog, name) = press_new(&mut h);
    assert_eq!(name, "Warm Spectrum", "the bare name, not the row key");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(4);
    let presets = &h.state().session.presets().gradients;
    let names: Vec<&str> = presets.iter().flat_map(|group| &group.items).map(|preset| preset.name.as_str()).collect();
    assert!(names.iter().all(|name| !name.contains('\u{1f}')), "no row key as a name: {names:?}");
    assert!(names.iter().any(|name| name.starts_with("Warm Spectrum")), "the new preset is named after the ringed one: {names:?}");
    let legacy = presets.iter().flat_map(|group| &group.subgroups).flat_map(|sub| &sub.items).filter(|p| p.name == "Warm Spectrum").count();
    assert_eq!(legacy, 1, "the legacy Warm Spectrum keeps its name");
}

#[test]
fn fill_picker_rename_and_delete_keep_the_qualified_ring() {
    use photocraft_engine::presets::{Group, gradients::GradientPreset};

    let (mut h, _) = harness(Tool::Gradient);
    let top = GradientPreset::new("Shared", &["000000", "ffffff"]);
    let legacy = GradientPreset::new("Shared", &["ff0000", "0000ff"]);
    let mut group = Group::new("User", vec![top.clone()]);
    group.subgroups = vec![Group::new("Legacy", vec![legacy])];
    h.state_mut().session.presets_mut().gradients = vec![group];
    h.run_steps(3);
    h.get_by_label("Gradient presets").click();
    h.run_steps(3);
    h.query_all_by_label("Legacy").next().expect("subgroup").click();
    h.run_steps(3);
    let folder = h.query_all_by_label("Legacy").next().unwrap().rect();
    h.query_all_by_label("Shared")
        .filter(|node| node.rect().top() > folder.top())
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("subgroup preset")
        .click();
    h.run_steps(3);
    let choose = |h: &mut AppHarness, label: &str| {
        h.get_by_label("Gradient Options").click();
        h.run_steps(3);
        h.query_all_by_label(label).find(|n| matches!(n.accesskit_node().role(), egui::accesskit::Role::MenuItem)).expect("gear action").click();
        h.run_steps(4);
    };
    choose(&mut h, "Rename Gradient…");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("Renamed".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().session.presets().gradients[0].subgroups[0].items[0].name, "Renamed");
    choose(&mut h, "Delete Gradient…");
    let groups = &h.state().session.presets().gradients;
    assert_eq!(groups[0].items[0], top);
    assert!(groups[0].subgroups[0].items.is_empty());
}
