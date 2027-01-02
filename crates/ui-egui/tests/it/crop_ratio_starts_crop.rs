//! #27078: choosing a ratio or size starts the crop, so Enter applies the fitted frame and a drag inside it moves the
//! image. One set before the Crop tool was picked only fits the frame: Enter starts that crop, the next Enter applies
//! it, and another tool changes nothing.

use craft::behavior::geometry::CropBox;
use craft::draw::ui::crop::{CROP_RATIOS, CropLength, CropRatio};
use craft::ui::runtime::env::UnitKind;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_ui_egui::PhotocraftApp;
use photocraft_ui_egui::control::{ControlRequest, Reply, handle};
use photocraft_ui_egui::crop_ui::{frame, pending};
use serde_json::{Value, json};

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// The app with a 400 × 300 document at 72 ppi, before the Crop tool is picked.
fn harness() -> Harness {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        crate::longer_scratch_wait();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.session.prefs.edit(|p| p.interface.language = "en".into());
        app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72, "background": "white"})).expect("new document");
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
        app
    });
    h.run_steps(4);
    h
}

/// Runs one control-channel request, which must succeed, then lets the app draw.
fn control(h: &mut Harness, method: &str, params: Value) {
    let ctx = h.ctx.clone();
    let (req, _rx) = ControlRequest::new(method, params.clone());
    match handle(h.state_mut(), &ctx, &req) {
        Reply::Done(v) => assert_eq!(v["ok"], true, "{method} {params}: {v}"),
        // Input the canvas takes on its next pass: the frames below deliver it.
        Reply::AfterInput => {}
        _ => panic!("{method} {params}: not done"),
    }
    h.run_steps(6);
}

fn pick_tool(h: &mut Harness, tool: &str) {
    control(h, "ui.set", json!({"tool": tool}));
}

/// Chooses `entry` in the options bar's preset list (the task bar under the frame has the same list).
fn choose(h: &mut Harness, entry: &str) {
    choose_in(h, 0, entry);
}

/// Chooses `entry` in the preset list `list` counts from the top: 0 is the options bar's, 1 the task bar's.
fn choose_in(h: &mut Harness, list: usize, entry: &str) {
    let mut lists: Vec<_> = h.get_all_by_role_and_label(Role::ComboBox, "Crop ratio").map(|list| list.rect()).collect();
    lists.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let at = lists.get(list).expect("the preset list").center();
    click_at(h, at);
    let at = h.get_by_label(entry).rect().center();
    click_at(h, at);
    h.run_steps(4);
}

/// A click of the mouse at `at`: hover, press, release over separate passes.
fn click_at(h: &mut Harness, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The centre of the options bar's field whose label starts with `field`.
fn field_at(h: &Harness, field: &str) -> egui::Pos2 {
    let fields = h.query_all_by_role(Role::SpinButton).filter(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with(field)));
    let top = fields.map(|node| node.rect()).min_by(|a, b| a.top().total_cmp(&b.top()));
    top.unwrap_or_else(|| panic!("the {field} field")).center()
}

/// Types `text` into the options bar's field whose label starts with `field`, then Tabs out of it.
fn type_into(h: &mut Harness, field: &str, text: &str) {
    let at = field_at(h, field);
    click_at(h, at);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn enter(h: &mut Harness) {
    control(h, "ui.key", json!({"key": "Enter"}));
}

fn size(h: &Harness) -> (u32, u32) {
    let size = h.state().session.active().expect("a document").doc.size;
    (size.width, size.height)
}

fn shown(h: &Harness) -> CropBox {
    frame(h.state()).expect("a frame")
}

#[test]
fn enter_crops_to_the_ratio_just_chosen() {
    let mut h = harness();
    pick_tool(&mut h, "crop");
    choose(&mut h, "1 : 1 (Square)");
    assert!(pending(h.state()), "the choice starts the crop");
    enter(&mut h);
    assert_eq!(size(&h), (300, 300));
}

#[test]
fn only_a_pick_from_the_list_hands_the_keyboard_to_the_canvas() {
    let mut h = harness();
    pick_tool(&mut h, "crop");
    choose(&mut h, "16 : 9");
    let focused = |h: &Harness| h.ctx.memory(|memory| memory.focused());
    let canvas = focused(&h).expect("the canvas has the keyboard after the pick");
    h.get_all_by_role_and_label(Role::ComboBox, "Crop ratio").next().expect("a preset list").focus();
    h.run_steps(4);
    assert_ne!(focused(&h), Some(canvas), "the list took the keyboard");

    let before = shown(&h).rect;
    let swap = h.get_by_label("Swaps height and width").rect().center();
    click_at(&mut h, swap);
    assert_ne!(shown(&h).rect, before, "the button swapped the ratio");
    assert_ne!(focused(&h), Some(canvas), "the swap button leaves the keyboard in the bar");
}

#[test]
fn swapping_a_square_ratio_does_not_start_a_crop() {
    let mut h = harness();
    h.state_mut().ui.tool_options.crop.ratio = CROP_RATIOS[1];
    pick_tool(&mut h, "crop");
    let swap = h.get_by_label("Swaps height and width").rect().center();
    click_at(&mut h, swap);
    assert!(!pending(h.state()), "the ratio is the one it was");
    pick_tool(&mut h, "move");
    assert_eq!(size(&h), (400, 300));
}

#[test]
fn swapping_the_original_ratio_of_a_square_document_does_not_start_a_crop() {
    let mut h = harness();
    h.state_mut().run("file.new", json!({"width": 300, "height": 300, "resolution": 72, "background": "white"})).expect("a square document");
    h.state_mut().ui.tool_options.crop.ratio = CropRatio::Original;
    pick_tool(&mut h, "crop");
    let swap = h.get_by_label("Swaps height and width").rect().center();
    click_at(&mut h, swap);
    assert!(!pending(h.state()), "both sides are the same, so the frame is the one it was");
    pick_tool(&mut h, "move");
    assert_eq!(size(&h), (300, 300));
}

#[test]
fn a_drag_inside_the_frame_just_fitted_repositions_the_crop() {
    let mut h = harness();
    pick_tool(&mut h, "crop");
    choose(&mut h, "1 : 1 (Square)");
    let before = shown(&h).rect;
    let events = json!([
        {"kind": "down", "x": 200.0, "y": 150.0},
        {"kind": "move", "x": 230.0, "y": 150.0},
        {"kind": "up", "x": 230.0, "y": 150.0},
    ]);
    control(&mut h, "ui.pointer", json!({"events": events}));
    let after = shown(&h).rect;
    assert!((after.width() - before.width()).abs() < 1e-3 && (after.height() - before.height()).abs() < 1e-3, "{before:?} -> {after:?}");
    assert!(after.x0 < before.x0 - 1.0, "the image moved right under the frame: {before:?} -> {after:?}");
}

#[test]
fn a_size_set_before_the_tool_crops_with_enter_and_never_by_picking_another_tool() {
    let mut h = harness();
    let crop = &mut h.state_mut().ui.tool_options.crop;
    crop.ratio = CropRatio::Size;
    crop.size.width = Some(CropLength::new(2.0, UnitKind::Inches));
    crop.size.height = Some(CropLength::new(2.0, UnitKind::Inches));
    crop.size.resolution = "72".into();

    pick_tool(&mut h, "crop");
    let fitted = shown(&h).rect;
    assert!((fitted.width() - fitted.height()).abs() < 1e-3, "the size's shape: {fitted:?}");
    pick_tool(&mut h, "move");
    assert_eq!(size(&h), (400, 300), "nobody edited the frame");

    pick_tool(&mut h, "crop");
    enter(&mut h);
    assert_eq!(size(&h), (400, 300), "the first Enter starts the crop");
    assert!(pending(h.state()));
    assert_eq!(shown(&h).rect, fitted);
    enter(&mut h);
    assert_eq!(size(&h), (144, 144), "the next one applies it");
}

#[test]
fn choosing_the_stored_ratio_fits_the_selections_frame_to_it() {
    for list in [0, 1] {
        let mut h = harness();
        let crop = &mut h.state_mut().ui.tool_options.crop;
        (crop.ratio, crop.ratio_fields) = (CROP_RATIOS[1], [1.0, 1.0]);
        h.state_mut().run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 100})).expect("a selection");
        pick_tool(&mut h, "crop");
        let selection = shown(&h).rect;
        assert!(!pending(h.state()) && selection.width() > selection.height() + 1.0, "the selection's own shape: {selection:?}");
        choose_in(&mut h, list, "1 : 1 (Square)");
        let fitted = shown(&h).rect;
        assert!(pending(h.state()) && (fitted.width() - fitted.height()).abs() < 1e-6, "list {list}: {fitted:?}");
    }
}

#[test]
fn both_sides_typed_over_the_selections_frame_fit_it() {
    for mode in [CropRatio::Free, CropRatio::Size] {
        let mut h = harness();
        h.state_mut().ui.tool_options.crop.ratio = mode;
        h.state_mut().run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 100})).expect("a selection");
        pick_tool(&mut h, "crop");
        type_into(&mut h, "Width", "3");
        type_into(&mut h, "Height", "2");
        let fitted = shown(&h).rect;
        assert!(pending(h.state()) && (fitted.width() / fitted.height() - 1.5).abs() < 1e-3, "{mode:?}: {fitted:?}");
    }
}

#[test]
fn escape_on_a_ratio_scrub_brings_the_stored_ratio_back_and_leaves_the_selections_frame() {
    let mut h = harness();
    let crop = &mut h.state_mut().ui.tool_options.crop;
    (crop.ratio, crop.ratio_fields) = (CROP_RATIOS[1], [1.0, 1.0]);
    let stored = crop.clone();
    h.state_mut().run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 100})).expect("a selection");
    pick_tool(&mut h, "crop");
    let selection = shown(&h).rect;
    let at = field_at(&h, "Width");
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    for step in 1..=4 {
        h.event(egui::Event::PointerMoved(at + egui::vec2(8.0 * step as f32, 0.0)));
        h.run_steps(1);
    }
    assert_ne!(h.state().ui.tool_options.crop.ratio_fields, stored.ratio_fields, "the scrub changed the ratio");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(h.state().ui.tool_options.crop, stored);
    assert!(!pending(h.state()), "the frame is still the selection's untouched one");
    assert_eq!(shown(&h).rect, selection);
}

#[test]
fn enter_after_picking_selection_crops_to_it() {
    for list in [0, 1] {
        let mut h = harness();
        h.state_mut().run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 100})).expect("a selection");
        pick_tool(&mut h, "crop");
        choose_in(&mut h, list, "Selection");
        enter(&mut h);
        assert_eq!(size(&h), (200, 100), "list {list}");
    }
}
