//! The layer mask's contextual task bar (#16753) through the real canvas, its widgets and the engine commands.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_engine::mask_view_cmds::MaskViewMode;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// Which layer carries the targeted mask.
#[derive(Clone, Copy, Debug)]
enum Kind {
    /// A pixel layer, its mask just added with Reveal All.
    Pixel,
    /// A new Curves adjustment layer, whose own mask is targeted.
    Adjustment,
}

/// A 400 x 300 document with a layer of `kind` whose mask is targeted, the Move tool, at 100 % and centred.
fn harness(kind: Kind) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    match kind {
        Kind::Pixel => {
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
        }
        Kind::Adjustment => {
            app.run("layer.newAdjustmentLayer.curves", json!({})).unwrap();
        }
    }
    let id = app.session.active().unwrap().active_layer.unwrap();
    assert!(app.ui.mask_target, "{kind:?}: the new mask is targeted");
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

fn mask(h: &AppHarness, id: LayerId) -> photocraft_doc::LayerMask {
    h.state().session.active().unwrap().doc.layer(id).unwrap().mask.clone().unwrap()
}

/// The mask's value across the document's middle row, every 8 pixels.
fn mask_row(h: &AppHarness, id: LayerId) -> Vec<f32> {
    let m = mask(h, id);
    (0..50).map(|i| m.surface.sample_channel(i * 8, 150, 0)).collect()
}

/// Paints a black-to-white gradient left to right into the layer's mask, so a change to it shows anywhere.
fn paint_mask_gradient(h: &mut AppHarness) {
    let gradient = json!({"from": [0, 0], "to": [399, 0], "colors": ["#000000", "#ffffff"], "target": "mask"});
    h.state_mut().session.execute("paint.gradient", gradient).unwrap();
    h.run_steps(3);
}

/// The left edge of the widget named `label` on screen.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

fn shows_mask_bar(h: &AppHarness) -> bool {
    h.query_by_label("Subtract from mask").is_some()
}

/// Whether the image bar shows: Remove background on a layer with pixels, Add from device on an empty one.
fn shows_image_bar(h: &AppHarness) -> bool {
    ["Remove background", "Add from device"].iter().any(|label| h.query_by_label(label).is_some())
}

/// Clicks the menu row named `label` in an open menu.
fn click_menu_row(h: &mut AppHarness, label: &str) {
    let rows = [Role::MenuItem, Role::MenuItemRadio, Role::MenuItemCheckBox];
    h.get_all_by_label(label).find(|n| rows.contains(&n.accesskit_node().role())).unwrap_or_else(|| panic!("no {label} row")).click();
    h.run_steps(4);
}

/// Opens the bar's ••• menu and clicks its row named `label`.
fn more_row(h: &mut AppHarness, label: &str) {
    h.get_by_label("More options").click();
    h.run_steps(4);
    click_menu_row(h, label);
}

/// Opens the Mask properties popover unless it is open.
fn open_properties(h: &mut AppHarness) {
    if !h.query_all_by_role(Role::Slider).any(|n| n.accesskit_node().label().as_deref() == Some("Density")) {
        h.get_by_label("Mask properties").click();
        h.run_steps(4);
    }
}

#[test]
fn translated_command_buttons_in_mask_task_bar() {
    let Some(lang) = crate::i18n::Lang::from_code("tr") else { return };
    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().run("prefs.set", json!({"path": "interface.language", "value": "tr"})).unwrap();
    h.run_steps(4);
    h.get_by_label(crate::i18n::tr(lang, "Mask properties")).click();
    h.run_steps(4);
    let translated = crate::i18n::tr(lang, "Select and Mask…");
    assert_ne!(translated, "Select and Mask…");
    assert!(h.query_by_role_and_label(Role::Button, "Select and Mask…").is_none());
    h.get_by_role_and_label(Role::Button, translated).click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some("select.selectAndMask")));
}

/// Types `text` into the popover's number field named `name` and commits it with Enter.
fn type_field(h: &mut AppHarness, name: &str, text: &str) {
    open_properties(h);
    h.get_all_by_label(name).find(|n| n.accesskit_node().role() == Role::SpinButton).unwrap_or_else(|| panic!("no {name} field")).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_all_by_label(name).find(|n| n.accesskit_node().role() == Role::SpinButton).unwrap_or_else(|| panic!("no {name} field")).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// Runs frames until the background jobs (Load as selection is one) have ended, ticking them as the app's frame does.
fn finish_jobs(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    for _ in 0..5000 {
        if !h.state().session.has_jobs() {
            break;
        }
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(!h.state().session.has_jobs(), "the jobs ended");
    h.run_steps(2);
}

#[test]
fn the_bar_shows_centred_under_the_canvas_for_a_pixel_or_adjustment_layer_mask() {
    for kind in [Kind::Pixel, Kind::Adjustment] {
        let (mut h, _) = harness(kind);
        assert!(super::eligible(h.state()), "{kind:?}");
        assert!(shows_mask_bar(&h), "{kind:?}: the mask bar shows");
        assert!(!shows_image_bar(&h), "{kind:?}: it replaces the image bar");
        let rect = h.state().ui.task_bar_shown.expect("the bar reports where it shows");
        let inspected = inspect_task_bar(&mut h);
        assert_eq!((inspected["visible"].as_bool(), inspected["rect"].clone()), (Some(true), json!(rect)), "{kind:?}: ui.inspect reports the bar");
        let view = crate::canvas::testing::view(h.state()).unwrap();
        let bottom = view.to_screen(craft::behavior::kurbo::Point::new(200.0, 300.0));
        assert!(rect[1] > bottom.y, "{kind:?}: below the canvas: bar top {} vs canvas bottom {}", rect[1], bottom.y);
        let centre = (rect[0] + rect[2]) / 2.0;
        assert!((centre - bottom.x).abs() < 1.5, "{kind:?}: centred on the canvas: bar centre {centre} vs canvas centre {}", bottom.x);
    }
}

#[test]
fn the_controls_run_left_to_right_in_the_reference_order() {
    let (h, _) = harness(Kind::Pixel);
    let order = ["Subtract from mask", "Add to mask", "Mask properties", "Disable mask", "Mask view", "More options"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
}

#[test]
fn no_mask_bar_with_a_selection_the_pixels_or_vector_mask_targeted_the_crop_tool_or_the_bar_off() {
    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().run("select.all", json!({})).unwrap();
    assert!(!super::eligible(h.state()), "a selection has its own bar");
    // Before the next draw, `ui.inspect` no longer reports last frame's mask bar.
    assert_eq!(inspect_task_bar(&mut h)["visible"].as_bool(), Some(false), "ui.inspect drops the bar at once");
    h.run_steps(3);
    assert!(!shows_mask_bar(&h));

    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().run("channel.target.composite", json!({})).unwrap();
    h.run_steps(4);
    assert!(!super::eligible(h.state()) && !shows_mask_bar(&h), "the layer's pixels targeted: no mask bar");
    assert!(shows_image_bar(&h), "the image bar comes back");

    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().run("layer.vectorMask.revealAll", json!({})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "vectorMask"})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.vector_mask_target, "the vector mask is targeted");
    assert!(!super::eligible(h.state()) && !shows_mask_bar(&h), "a vector mask is not this bar's");

    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(4);
    assert!(!super::eligible(h.state()) && !shows_mask_bar(&h), "the Crop tool has its own bar");

    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().ui.panels.context_task_bar = false;
    h.run_steps(4);
    assert!(!shows_mask_bar(&h), "Window > Contextual Task Bar off: no bar");
}

#[test]
fn a_video_layer_with_its_mask_targeted_keeps_the_image_bar() {
    let (mut h, _) = harness(Kind::Pixel);
    h.state_mut().run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#2f6fb5"})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().sync_views();
    h.state_mut().ui.mask_target = true;
    h.run_steps(4);
    let st = h.state().session.active().unwrap();
    let video = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(video.video.is_some() && video.mask.is_some(), "a masked video layer is active");
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"), "its mask is targeted");
    assert!(!super::eligible(h.state()) && !shows_mask_bar(&h), "a video layer has no mask bar");
    assert!(shows_image_bar(&h), "it keeps the image bar");
}

#[test]
fn subtract_and_add_pick_the_brush_with_the_mask_colours_and_no_step() {
    let (mut h, _) = harness(Kind::Pixel);
    let before = history(&h);
    let near = |c: [f32; 4], v: f32| c[..3].iter().all(|x| (x - v).abs() < 1e-3);
    h.get_by_label("Subtract from mask").click();
    h.run_steps(4);
    let (tool, fg, bg) = (h.state().ui.tool, h.state().session.tools.foreground, h.state().session.tools.background);
    assert_eq!(tool, Tool::Brush, "Subtract from mask picks the Brush");
    assert!(near(fg, 0.0) && near(bg, 1.0), "black over white: {fg:?} / {bg:?}");
    assert_eq!(history(&h), before, "no history step");

    h.get_by_label("Add to mask").click();
    h.run_steps(4);
    let (tool, fg, bg) = (h.state().ui.tool, h.state().session.tools.foreground, h.state().session.tools.background);
    assert_eq!(tool, Tool::Brush, "Add to mask picks the Brush");
    assert!(near(fg, 1.0) && near(bg, 0.0), "white over black: {fg:?} / {bg:?}");
    assert_eq!(history(&h), before, "no history step");
}

#[test]
fn mask_properties_edit_density_and_feather_one_named_step_each() {
    for kind in [Kind::Pixel, Kind::Adjustment] {
        let (mut h, id) = harness(kind);
        open_properties(&mut h);
        for label in ["Density", "Feather", "Select and Mask…"] {
            assert!(h.query_all_by_label(label).next().is_some(), "{kind:?}: the popover has {label}");
        }
        let before = history(&h);
        type_field(&mut h, "Density", "40");
        assert!((mask(&h, id).density - 0.4).abs() < 1e-3, "{kind:?}: density {}", mask(&h, id).density);
        assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Layer Mask Density Change")), "{kind:?}");

        type_field(&mut h, "Feather", "5000");
        assert!((mask(&h, id).feather - 1000.0).abs() < 1e-3, "{kind:?}: Feather past its range lands at 1000 px, not {}", mask(&h, id).feather);
        assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 2, Some("Layer Mask Feather Change")), "{kind:?}");

        type_field(&mut h, "Density", "150");
        assert!((mask(&h, id).density - 1.0).abs() < 1e-3, "{kind:?}: Density past its range lands at 100 %, not {}", mask(&h, id).density);
        assert_eq!(mask(&h, id).feather, 1000.0, "{kind:?}: Feather stays");
    }
}

#[test]
fn disable_and_enable_mask_toggle_it_with_named_steps() {
    let (mut h, id) = harness(Kind::Pixel);
    let before = history(&h);
    h.get_by_label("Disable mask").click();
    h.run_steps(4);
    assert!(!mask(&h, id).enabled, "the mask is off");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Disable Layer Mask")));
    assert!(h.query_by_label("Disable mask").is_none(), "the button now enables");
    h.get_by_label("Enable mask").click();
    h.run_steps(4);
    assert!(mask(&h, id).enabled, "the mask is on again");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 2, Some("Enable Layer Mask")));
}

/// The atlas picture (texture and the corner of its cell) the last frame painted on the button named `label`.
fn button_icon(h: &AppHarness, label: &str) -> (egui::TextureId, egui::Pos2) {
    fn find(shape: &egui::Shape, button: egui::Rect) -> Option<(egui::TextureId, egui::Pos2)> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, button)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|shape| find(&shape.shape, button)),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && button.contains_rect(mesh.calc_bounds()) => {
                mesh.vertices.first().map(|v| (mesh.texture_id, v.uv))
            }
            egui::Shape::Rect(rect) if button.contains_rect(rect.rect) => rect.brush.as_ref().map(|brush| (brush.fill_texture_id, brush.uv.min)),
            _ => None,
        }
    }
    let button = h.get_by_label(label).rect().expand(1.0);
    h.output().shapes.iter().find_map(|shape| find(&shape.shape, button)).unwrap_or_else(|| panic!("no icon on {label}"))
}

/// #29092: the switch shows what a click does, a crossed-out mask while the mask is on and a plain one while it is off.
#[test]
fn the_mask_switch_shows_another_icon_while_the_mask_is_off() {
    let (mut h, _) = harness(Kind::Pixel);
    let on = button_icon(&h, "Disable mask");
    h.get_by_label("Disable mask").click();
    h.run_steps(4);
    assert_ne!(button_icon(&h, "Enable mask"), on, "the icon changes with the mask's state");
    h.get_by_label("Enable mask").click();
    h.run_steps(4);
    assert_eq!(button_icon(&h, "Disable mask"), on, "and comes back with the mask");

    // The crossed-out glyph is the one of a mask that is on: ink where only the diagonal runs.
    let (crossed, _) = super::toggle_look(true);
    let (_, svg) = crate::icon_data::ICONS.iter().find(|(name, _)| *name == crossed.name()).expect("the crossed-out mask is PhotoCraft's own glyph");
    let size = egui::load::SizeHint::Size { width: 96, height: 96, maintain_aspect_ratio: true };
    let image = egui_extras::image::load_svg_bytes_with_size(svg, size, &Default::default()).unwrap();
    // In units of the 24-unit drawing.
    let ink = |x: usize, y: usize| image[(x * 4, y * 4)].a() > 64;
    assert!(ink(3, 3) && ink(12, 12) && ink(21, 21), "a stroke from corner to corner");
    assert!(ink(14, 10) && ink(10, 14), "over the mask's disc");
    assert!(!ink(13, 11) && !ink(11, 13), "set off from the disc on both sides");
}

#[test]
fn the_mask_view_menu_switches_the_view_with_no_step() {
    let (mut h, _) = harness(Kind::Pixel);
    let view = |h: &AppHarness| photocraft_engine::mask_view_cmds::current(h.state().session.active().unwrap()).map(|v| v.mode);
    let before = history(&h);
    assert_eq!(view(&h), None, "On Layers by default");
    for (row, expected) in [("Black and White", Some(MaskViewMode::Gray)), ("Overlay", Some(MaskViewMode::Overlay)), ("On Layers", None)] {
        h.get_by_label("Mask view").click();
        h.run_steps(4);
        click_menu_row(&mut h, row);
        assert_eq!(view(&h), expected, "{row}");
        assert!(shows_mask_bar(&h), "{row}: the bar stays while the mask shows");
    }
    assert_eq!(history(&h), before, "no history step");
}

/// #23457: the mask's rows come first, set off from the bar's own by a rule.
#[test]
fn the_more_menu_lists_the_mask_rows_above_the_bar_rows() {
    for kind in [Kind::Pixel, Kind::Adjustment] {
        let (mut h, _) = harness(kind);
        h.get_by_label("More options").click();
        h.run_steps(4);
        let mut rows: Vec<(egui::Rect, String)> = [Role::MenuItem, Role::MenuItemCheckBox]
            .into_iter()
            .flat_map(|role| h.query_all_by_role(role))
            .filter_map(|n| Some((n.rect(), n.accesskit_node().label()?)))
            .collect();
        rows.sort_by(|a, b| a.0.min.y.total_cmp(&b.0.min.y));
        let labels: Vec<&str> = rows.iter().map(|(_, label)| label.as_str()).collect();
        let order = ["Reset layer mask", "Invert Mask", "Load as selection", "More Properties", "Hide bar", "Reset bar position", "Pin bar position"];
        assert_eq!(labels, order, "{kind:?}");
        let gaps: Vec<f32> = rows.windows(2).map(|w| w[1].0.min.y - w[0].0.max.y).collect();
        let rule = gaps[3];
        assert!(gaps.iter().enumerate().all(|(i, gap)| i == 3 || *gap < rule), "{kind:?}: the rule is below More Properties: {gaps:?}");
    }
}

#[test]
fn more_properties_shows_the_panel_and_never_hides_it() {
    let (mut h, _) = harness(Kind::Pixel);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(false)).unwrap();
    h.run_steps(2);
    assert!(!crate::panel_docking::is_front(h.state(), "properties"));
    for pick in ["from closed", "already in front"] {
        more_row(&mut h, "More Properties");
        assert!(crate::panel_docking::is_front(h.state(), "properties"), "{pick}: the row shows the Properties panel");
    }
}

#[test]
fn the_more_menu_resets_inverts_and_loads_the_mask() {
    let (mut h, id) = harness(Kind::Pixel);
    paint_mask_gradient(&mut h);
    let painted = mask_row(&h, id);
    assert!(painted[2] < 0.25 && painted[47] > 0.75, "the mask runs from hidden to shown: {painted:?}");

    let before = history(&h);
    more_row(&mut h, "Invert Mask");
    for (x, (was, now)) in painted.iter().zip(mask_row(&h, id)).enumerate() {
        assert!((1.0 - was - now).abs() < 0.02, "the mask at sample {x} inverts: {was} to {now}");
    }
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Invert")));

    h.state_mut().run("layer.layerMask.edit", json!({"layer": id.0, "density": 40})).unwrap();
    h.run_steps(3);
    let before = history(&h);
    more_row(&mut h, "Reset layer mask");
    assert!(mask_row(&h, id).iter().all(|v| (v - 1.0).abs() < 1e-3), "the whole mask is white");
    assert!((mask(&h, id).density - 0.4).abs() < 1e-3, "Density stays");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Reset mask")));

    paint_mask_gradient(&mut h);
    let before = history(&h);
    more_row(&mut h, "Load as selection");
    finish_jobs(&mut h);
    let st = h.state().session.active().unwrap();
    let selection = st.doc.selection.as_ref().expect("the mask is loaded as the selection");
    let (left_edge, right_edge) = (selection.sample_channel(16, 150, 0), selection.sample_channel(383, 150, 0));
    assert!(left_edge < 0.25 && right_edge > 0.75, "selected where the mask shows the layer: {left_edge} / {right_edge}");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Load Selection")));
    h.run_steps(3);
    assert!(!shows_mask_bar(&h), "with a selection the mask bar gives way");
    assert!(h.query_by_label("Modify selection").is_some(), "the selection bar takes its place");
}

#[test]
fn the_mask_properties_popover_is_closed_when_the_bar_comes_back() {
    let (mut h, _) = harness(Kind::Pixel);
    let open = |h: &AppHarness| h.query_all_by_role(Role::Slider).any(|n| n.accesskit_node().label().as_deref() == Some("Density"));
    open_properties(&mut h);
    assert!(open(&h), "the popover opens");
    h.state_mut().run("select.all", json!({})).unwrap();
    h.run_steps(4);
    assert!(!shows_mask_bar(&h) && !open(&h), "a selection takes the bar and its popover down");
    h.state_mut().run("select.deselect", json!({})).unwrap();
    h.run_steps(4);
    assert!(shows_mask_bar(&h), "the bar comes back");
    assert!(!open(&h), "its popover stays closed until it is clicked");
}
