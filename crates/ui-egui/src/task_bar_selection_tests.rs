//! #16752: the selection's contextual task bar through the real canvas: it shows under an active selection in place
//! of the image layer bar, holds its controls in order, runs each command as one history step and follows the
//! selection.

use craft::behavior::kurbo::Point;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The image layer bar's first button: present only while that bar shows.
const IMAGE_BAR: &str = "Remove background";

/// A 400 x 300 document at 100 %, centred, with a 120 x 80 selection at 50,60.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 60, "width": 120, "height": 80})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 700.0)).build_app(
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
    h
}

/// `ui.inspect`'s `taskBar`, through the control channel.
fn inspect_task_bar(h: &mut AppHarness) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    reply["result"]["taskBar"].clone()
}

/// The bar's rect on screen as `ui.inspect` reports it, `[x0, y0, x1, y1]`.
fn bar_rect(h: &mut AppHarness) -> [f32; 4] {
    let bar = inspect_task_bar(h);
    assert_eq!(bar["visible"], json!(true), "the task bar shows: {bar}");
    let v: Vec<f32> = bar["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    [v[0], v[1], v[2], v[3]]
}

fn to_screen(h: &AppHarness, x: f64, y: f64) -> egui::Pos2 {
    crate::canvas::testing::view(h.state()).unwrap().to_screen(Point::new(x, y))
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn undo_label(h: &AppHarness) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_owned)
}

/// Runs `id` the way a menu does, then lets the canvas settle.
fn run(h: &mut AppHarness, id: &str, params: serde_json::Value) {
    h.state_mut().run(id, params).unwrap();
    h.state_mut().sync_views();
    h.run_steps(4);
}

/// The top edge of the widget named `label` on screen.
fn top(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.y
}

/// The left edge of the widget named `label` on screen.
fn left(h: &AppHarness, label: &str) -> f32 {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("no {label}")).rect().min.x
}

/// Clicks the bar's widget named `label`.
fn click(h: &mut AppHarness, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

#[test]
fn bar_shows_under_the_selection_in_place_of_the_image_bar() {
    let mut h = harness();
    let rect = bar_rect(&mut h);
    let bottom = to_screen(&h, 110.0, 140.0);
    assert!(rect[1] > bottom.y, "below the selection: bar top {} vs selection bottom {}", rect[1], bottom.y);
    assert!(((rect[0] + rect[2]) / 2.0 - bottom.x).abs() <= 1.0, "centred under the selection's middle {}: {rect:?}", bottom.x);
    assert!(h.query_by_label(IMAGE_BAR).is_none(), "the image layer bar steps aside");
    assert!(h.query_by_label("Deselect").is_some(), "the selection bar draws");

    run(&mut h, "select.deselect", json!({}));
    assert!(h.query_by_label("Deselect").is_none(), "no selection, no selection bar");
    assert!(h.query_by_label(IMAGE_BAR).is_some(), "the image layer bar is back");
}

#[test]
fn a_whole_canvas_selection_puts_the_bar_under_the_canvas_centred() {
    let mut h = harness();
    run(&mut h, "select.all", json!({}));
    let rect = bar_rect(&mut h);
    let bottom = to_screen(&h, 200.0, 300.0);
    assert!(rect[1] > bottom.y, "below the canvas: bar top {} vs canvas bottom {}", rect[1], bottom.y);
    assert!(rect[0] < bottom.x && rect[2] > bottom.x, "centred under the canvas: {rect:?} around {}", bottom.x);
    assert!(h.query_by_label(IMAGE_BAR).is_none(), "still the selection bar");
}

#[test]
fn controls_come_in_order_and_modify_selection_lists_its_entries() {
    let mut h = harness();
    let rect = bar_rect(&mut h);
    let order = ["Modify selection", "Invert selection", "Create mask from selection", "Fill selection", "New adjustment layer", "More options", "Deselect"];
    let xs: Vec<f32> = order.iter().map(|label| left(&h, label)).collect();
    assert!(xs.windows(2).all(|w| w[0] < w[1]), "left to right {order:?}: {xs:?}");
    assert!(xs.iter().all(|x| *x >= rect[0] && *x <= rect[2]), "all inside the bar {rect:?}: {xs:?}");

    click(&mut h, "Modify selection");
    let entries =
        ["Transform Selection", "Select Border…", "Smooth Selection…", "Expand Selection…", "Contract Selection…", "Feather Selection…", "Select and Mask…"];
    let ys: Vec<f32> = entries.iter().map(|label| top(&h, label)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "top to bottom {entries:?}: {ys:?}");

    click(&mut h, "Feather Selection…");
    assert!(h.state().dialog_open(), "Feather Selection opens its dialog");
}

/// #23454: the reference's order, which every bar shares.
#[test]
fn the_more_menu_lists_hide_reset_pin() {
    let mut h = harness();
    click(&mut h, "More options");
    let mut rows: Vec<(f32, String)> = [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter_map(|n| Some((n.rect().min.y, n.accesskit_node().label()?)))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let labels: Vec<&str> = rows.iter().map(|(_, label)| label.as_str()).collect();
    assert_eq!(labels, ["Hide bar", "Reset bar position", "Pin bar position"]);
}

/// #29039: the icon opens the Adjustments panel, whatever its state, and changes nothing in the document.
#[test]
fn new_adjustment_layer_brings_the_adjustments_panel_to_the_front() {
    let mut h = harness();
    let is_front = |h: &AppHarness| crate::panel_docking::is_front(h.state(), "adjustments");
    let show_panel = |h: &mut AppHarness, id: &str, show: bool| {
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, id, json!({"show": show})).unwrap();
        h.run_steps(4);
    };
    let document = |h: &AppHarness| {
        let st = h.state().session.active().unwrap();
        (st.history.past_len(), st.doc.layers.len(), st.active_layer, st.doc.selection.is_some())
    };
    let before = document(&h);

    show_panel(&mut h, "window.panel.properties", true);
    assert!(!is_front(&h), "Properties covers Adjustments");
    click(&mut h, "New adjustment layer");
    assert!(is_front(&h), "from behind another tab");
    assert!(h.query_by_label("Levels…").is_none(), "no menu opens");

    click(&mut h, "New adjustment layer");
    assert!(is_front(&h), "a panel in front stays");

    show_panel(&mut h, "window.panel.adjustments", false);
    assert!(!is_front(&h), "the panel is closed");
    click(&mut h, "New adjustment layer");
    assert!(is_front(&h), "a closed panel reopens");

    assert_eq!(document(&h), before, "no layer, no history step, the same selection");
    bar_rect(&mut h);
}

#[test]
fn each_button_runs_its_command_as_one_step() {
    let mut h = harness();
    let before = history(&h);
    click(&mut h, "Invert selection");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Select Inverse")), "Invert selection");

    let before = history(&h);
    click(&mut h, "Deselect");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Deselect")), "Deselect");
    assert!(h.query_by_label("Deselect").is_none(), "the bar goes with the selection");

    let mut h = harness();
    run(&mut h, "layer.new.layer", json!({}));
    run(&mut h, "select.rect", json!({"x": 50, "y": 60, "width": 120, "height": 80}));
    let before = history(&h);
    click(&mut h, "Create mask from selection");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Add Layer Mask")), "Create mask from selection");
    assert!(h.query_by_label("Create mask from selection").is_none(), "the selection bar goes once the mask takes the selection");
    // The layer mask's bar takes its place (#23454).
    assert!(h.query_by_label("Subtract from mask").is_some(), "the layer mask bar shows");
    assert_eq!(inspect_task_bar(&mut h)["visible"], json!(true), "ui.inspect reports the layer mask bar");
}

/// #29027: the Layer menu greys Reveal Selection on the Background, the bar's icon does not.
#[test]
fn create_mask_turns_the_background_into_a_masked_layer_in_one_step() {
    let mut h = harness();
    let before = history(&h);
    let background = h.state().session.active().unwrap().doc.background().expect("the document starts on its Background").id;
    click(&mut h, "Create mask from selection");

    let st = h.state().session.active().unwrap();
    let layer = st.doc.layer(background).unwrap();
    assert_eq!(layer.name, "Layer 0");
    assert!(st.doc.background().is_none(), "a normal layer now");
    let mask = &layer.mask.as_ref().expect("the selection became the mask").surface;
    assert!(mask.pixel(100, 100)[0] > mask.pixel(10, 10)[0], "it shows the selected part and hides the rest");
    assert!(st.doc.selection.is_none(), "the mask takes the selection");
    assert_eq!((history(&h), undo_label(&h).as_deref()), (before + 1, Some("Add Layer Mask")));
    assert!(h.query_by_label("Subtract from mask").is_some(), "the layer mask bar takes the bar's place");

    run(&mut h, "edit.undo", json!({}));
    let doc = &h.state().session.active().unwrap().doc;
    assert!(doc.background().is_some_and(|l| l.id == background && l.mask.is_none()), "one undo brings the Background back");
    assert!(doc.selection.is_some(), "and the selection");
}

/// Indexed Color has no layer masks, so its Background keeps the icon off.
#[test]
fn create_mask_stays_greyed_on_an_indexed_background() {
    let mut h = harness();
    run(&mut h, "image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false}));
    assert_eq!(h.state().session.active().unwrap().doc.mode, photocraft_color::ColorMode::Indexed);
    if h.state().session.active().unwrap().doc.selection.is_none() {
        run(&mut h, "select.rect", json!({"x": 50, "y": 60, "width": 120, "height": 80}));
    }
    assert!(h.get_by_label("Create mask from selection").accesskit_node().is_disabled(), "the icon is greyed");
    let before = history(&h);
    click(&mut h, "Create mask from selection");
    assert_eq!(history(&h), before, "the greyed icon does nothing");
}

/// A Background with Lock All would refuse the command, so its icon stays greyed.
#[test]
fn create_mask_stays_greyed_on_a_background_with_lock_all() {
    let mut h = harness();
    run(&mut h, "layer.setProps", json!({"locks": {"all": true}}));
    assert!(h.state().session.active().unwrap().doc.background().is_some_and(|l| l.locks.all), "the Background has Lock All");
    assert!(h.get_by_label("Create mask from selection").accesskit_node().is_disabled(), "the icon is greyed");
    let before = history(&h);
    click(&mut h, "Create mask from selection");
    assert_eq!(history(&h), before, "the greyed icon does nothing");
}

#[test]
fn bar_follows_the_selection_and_a_new_one_drops_a_moved_place() {
    let mut h = harness();
    let first = bar_rect(&mut h);
    run(&mut h, "select.rect", json!({"x": 200, "y": 150, "width": 100, "height": 60}));
    let moved = bar_rect(&mut h);
    assert!(moved[0] > first[0] && moved[1] > first[1], "the bar moved with the selection: {first:?} → {moved:?}");
    assert!(moved[1] > to_screen(&h, 200.0, 210.0).y, "under the new selection: {moved:?}");

    // A bar the user dragged keeps its offset for this selection, and a new selection puts it back under that one.
    h.state_mut().ui.panels.task_bar.offset = Some([40.0, 30.0]);
    h.run_steps(3);
    assert!(h.state().ui.panels.task_bar.offset.is_some(), "the same selection keeps the offset");
    run(&mut h, "select.rect", json!({"x": 60, "y": 40, "width": 80, "height": 50}));
    assert_eq!(h.state().ui.panels.task_bar.offset, None, "a new selection is a new place");
}
