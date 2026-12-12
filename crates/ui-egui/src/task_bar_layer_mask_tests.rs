//! A targeted layer mask's contextual task bar (#16753) through the real canvas, its widgets and the existing commands.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerId, LayerMask};
use photocraft_engine::mask_view_cmds::{self, MaskViewMode};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with the Move tool whose new layer made by `setup` has a layer mask, targeted: a new pixel
/// layer is filled and gets a revealing mask.
fn harness_with(setup: &str) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run(setup, json!({})).unwrap();
    if setup == "layer.new.layer" {
        // Filled, so the image bar it replaces would show Remove background.
        app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
    }
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    (h, id)
}

/// A pixel layer with a revealing layer mask, targeted.
fn harness() -> (AppHarness, LayerId) {
    harness_with("layer.new.layer")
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

fn undo_label(h: &AppHarness) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

fn mask(h: &AppHarness, id: LayerId) -> LayerMask {
    h.state().session.active().unwrap().doc.layer(id).unwrap().mask.clone().expect("the layer keeps its mask")
}

/// Whether the mask bar is on screen: its own first member.
fn shown(h: &AppHarness) -> bool {
    h.query_by_label("Subtract from mask").is_some()
}

/// The left edge of the widget named `label` on screen.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

/// Opens the ⋯ menu and runs its row named `row`.
fn more_row(h: &mut AppHarness, row: &str) {
    h.get_by_label("More options").click();
    h.run_steps(3);
    h.get_by_label(row).click();
    h.run_steps(4);
}

/// Types `text` into the Mask properties popover's field named `name` and commits it with Enter.
fn type_property(h: &mut AppHarness, name: &str, text: &str) {
    h.query_all_by_label(name)
        .find(|n| matches!(n.accesskit_node().role(), Role::SpinButton | Role::TextInput))
        .unwrap_or_else(|| panic!("the {name} field"))
        .click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

#[test]
fn bar_shows_centred_under_the_canvas_for_pixel_and_adjustment_layer_masks() {
    for setup in ["layer.new.layer", "layer.newAdjustmentLayer.levels"] {
        let (mut h, _) = harness_with(setup);
        assert!(shown(&h), "{setup}: a targeted mask shows its bar");
        assert!(h.query_by_label("Remove background").is_none(), "{setup}: in place of the image bar");
        let bar = inspect_task_bar(&mut h);
        assert_eq!(bar["visible"], json!(true), "{setup}: ui.inspect reports the bar: {bar}");
        let rect: Vec<f32> = bar["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
        let view = crate::canvas::testing::view(h.state()).unwrap();
        let bottom = view.to_screen(craft::behavior::kurbo::Point::new(200.0, 300.0));
        assert!(rect[1] > bottom.y, "{setup}: below the canvas: bar top {} vs canvas bottom {}", rect[1], bottom.y);
        assert!(((rect[0] + rect[2]) / 2.0 - bottom.x).abs() < 2.0, "{setup}: centred under the canvas: {rect:?} around {}", bottom.x);
        let first = left(&h, "Subtract from mask");
        assert!(first >= rect[0] && first <= rect[2], "{setup}: the members are inside the reported bar");
    }
}

#[test]
fn controls_come_left_to_right_without_enhance_edge() {
    let (h, _) = harness();
    let order = ["Subtract from mask", "Add to mask", "Mask properties", "Disable mask", "Mask view", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    assert!(h.query_by_label("Enhance edge").is_none(), "no AI refinement to offer");
}

#[test]
fn no_bar_with_a_selection_another_target_several_layers_or_other_bars() {
    let (mut h, _) = harness();
    h.state_mut().run("select.all", json!({})).unwrap();
    h.run_steps(3);
    assert!(!shown(&h) && !crate::tools::mask_task_bar::eligible(h.state()), "a selection: no mask bar");

    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"maskTarget": false}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(3);
    assert!(!shown(&h), "the pixels targeted: no mask bar");
    assert!(h.query_by_label("Remove background").is_some(), "the image bar comes back");
    assert_eq!(inspect_task_bar(&mut h)["visible"], json!(true));

    let (mut h, id) = harness();
    h.state_mut().run("layer.vectorMask.revealAll", json!({"layer": id.0})).unwrap();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"vectorMaskTarget": true}));
    let ctx = h.ctx.clone();
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(3);
    assert!(h.state().vector_mask_targeted(), "ui.set targets the vector mask");
    assert!(!shown(&h) && !crate::tools::mask_task_bar::eligible(h.state()), "the vector mask targeted: no mask bar");

    let (mut h, id) = harness();
    let other = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": other, "mode": "add"})).unwrap();
    h.run_steps(3);
    assert!(!shown(&h) && !crate::tools::mask_task_bar::eligible(h.state()), "two layers selected: no bar");

    let (mut h, _) = harness();
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(3);
    assert!(!shown(&h), "the Crop tool has its own bar");

    let (mut h, _) = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(!shown(&h) && !crate::tools::mask_task_bar::eligible(h.state()), "Free Transform shows its own bar");

    let (mut h, _) = harness();
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(3);
    assert!(!shown(&h), "Window > Contextual Task Bar off: no bar");
    assert_eq!(inspect_task_bar(&mut h)["visible"], json!(false));
}

#[test]
fn subtract_and_add_pick_the_brush_with_the_mask_colours_and_no_step() {
    let (mut h, _) = harness();
    let before = history(&h);
    for (button, fg, bg) in [("Subtract from mask", 0.0, 1.0), ("Add to mask", 1.0, 0.0)] {
        h.state_mut().ui.tool = Tool::Move;
        h.state_mut().run("tools.setColors", json!({"foreground": "#808080", "background": "#808080"})).unwrap();
        h.run_steps(2);
        h.get_by_label(button).click();
        h.run_steps(4);
        let app = h.state();
        assert_eq!(app.ui.tool, Tool::Brush, "{button}: the Brush tool");
        let (f, b) = (app.session.tools.foreground, app.session.tools.background);
        assert!(f[..3].iter().all(|c| (c - fg).abs() < 1e-3) && b[..3].iter().all(|c| (c - bg).abs() < 1e-3), "{button}: {f:?} on {b:?}");
        assert_eq!(history(&h), before, "{button}: no history step");
        assert!(shown(&h), "{button}: the bar stays with the Brush tool");
    }
}

#[test]
fn mask_properties_set_density_and_feather_one_named_step_each() {
    let (mut h, id) = harness();
    h.get_by_label("Mask properties").click();
    h.run_steps(3);
    assert!(h.query_by_label("Select and Mask…").is_some(), "the popover offers Select and Mask…");

    let before = history(&h);
    type_property(&mut h, "Density", "40");
    assert!((mask(&h, id).density - 0.4).abs() < 1e-4, "density {}", mask(&h, id).density);
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Layer Mask Density Change")));

    type_property(&mut h, "Density", "150");
    assert!((mask(&h, id).density - 1.0).abs() < 1e-4, "150 % lands at 100 %: {}", mask(&h, id).density);
    assert_eq!(history(&h), before + 2, "one step");

    type_property(&mut h, "Feather", "5000");
    assert!((mask(&h, id).feather - 1000.0).abs() < 1e-3, "5000 px lands at 1000 px: {}", mask(&h, id).feather);
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 3, Some("Layer Mask Feather Change")));
    assert!(!h.state().dialog_open(), "the clamp raises no alert");
}

#[test]
fn disable_mask_toggles_the_mask_with_named_steps() {
    let (mut h, id) = harness();
    h.get_by_label("Disable mask").click();
    h.run_steps(4);
    assert!(!mask(&h, id).enabled);
    assert_eq!(undo_label(&h).as_deref(), Some("Disable Layer Mask"));
    assert!(shown(&h), "a disabled mask keeps its bar");
    h.get_by_label("Disable mask").click();
    h.run_steps(4);
    assert!(mask(&h, id).enabled);
    assert_eq!(undo_label(&h).as_deref(), Some("Enable Layer Mask"));
}

#[test]
fn mask_view_menu_switches_views_without_a_step() {
    let (mut h, _) = harness();
    let before = history(&h);
    let view = |h: &AppHarness| mask_view_cmds::current(h.state().session.active().unwrap()).map(|v| v.mode);
    let checked = |h: &AppHarness, entry: &str| h.get_by_label(entry).accesskit_node().toggled().is_some_and(|t| t != egui::accesskit::Toggled::False);
    h.get_by_label("Mask view").click();
    h.run_steps(3);
    assert!(checked(&h, "On Layers") && !checked(&h, "Black and White") && !checked(&h, "Overlay"), "On Layers by default");
    for (entry, want) in
        [("Black and White", Some(MaskViewMode::Gray)), ("Overlay", Some(MaskViewMode::Overlay)), ("Overlay", Some(MaskViewMode::Overlay)), ("On Layers", None)]
    {
        if h.query_by_label(entry).is_none() {
            h.get_by_label("Mask view").click();
            h.run_steps(3);
        }
        h.get_by_label(entry).click();
        h.run_steps(4);
        assert_eq!(view(&h), want, "{entry}");
        assert!(shown(&h), "{entry}: the bar stays");
    }
    assert_eq!(history(&h), before, "views are no history step");
}

#[test]
fn more_menu_resets_inverts_and_loads_the_mask() {
    let (mut h, id) = harness_with("layer.new.layer");
    h.state_mut().run("layer.layerMask.hideAll", json!({"layer": id.0})).unwrap();
    h.state_mut().run("layer.layerMask.edit", json!({"layer": id.0, "density": 50, "feather": 3})).unwrap();
    h.run_steps(3);
    let white = |m: &LayerMask| m.surface.sample_channel(10, 10, 0) > 0.999 && m.surface.sample_channel(390, 290, 0) > 0.999;

    let before = history(&h);
    more_row(&mut h, "Reset layer mask");
    let m = mask(&h, id);
    assert!(white(&m), "the mask is white after Reset");
    assert_eq!((m.density, m.feather, m.enabled), (0.5, 3.0, true), "Reset keeps the mask's properties");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Reset mask")));

    more_row(&mut h, "Invert Mask");
    assert!(mask(&h, id).surface.sample_channel(10, 10, 0) < 0.001, "Invert flips the mask, not the pixels");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 2, Some("Invert")));

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(2);
    more_row(&mut h, "Load as selection");
    for _ in 0..200 {
        if h.state().session.active().unwrap().doc.selection.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    assert!(h.state().session.active().unwrap().doc.selection.is_some(), "the white mask loads as a selection");
    assert_eq!(undo_label(&h).as_deref(), Some("Load Selection"));
    assert!(!shown(&h), "with a selection the mask bar gives way");
}

#[test]
fn reset_refuses_a_layer_without_a_pixel_mask() {
    let (mut h, _) = harness();
    let bare = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let before = history(&h);
    assert!(h.state_mut().run(photocraft_engine::layer_mask_props_cmds::RESET, json!({"layer": bare})).is_err());
    assert_eq!(history(&h), before, "no step");
}
