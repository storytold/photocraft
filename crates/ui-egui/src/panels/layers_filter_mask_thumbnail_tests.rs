//! #30612: the Smart Filters row of the Layers panel shows its mask thumbnail only while the smart object has a
//! filter mask. Without one the row keeps its eye and its label. Adding the mask brings the thumbnail back, and so does
//! undoing the deletion. A white filter mask that a PSD carries as "no mask" (enabled, not linked; #10956) is no mask in
//! the document, so its row shows no thumbnail either.

use craft::layers::ui::tree::LayerPart;
use photocraft_doc::LayerContent;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id, row_drawn, thumb_on};

const ADD: &str = "layer.smartFilter.addFilterMask";
const DELETE: &str = "layer.smartFilter.deleteFilterMask";
const ROW: &str = "Smart Filters";

/// A smart object named "Smart" with one smart filter; the filter brings a white filter mask.
fn setup() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Smart"})).unwrap();
    s.execute("edit.fill", json!({"color": "#806040"})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    harness(s)
}

fn run(h: &mut H, id: &str) {
    h.state_mut().session.execute(id, json!({})).unwrap();
    h.run_steps(8);
}

fn has_mask(h: &H) -> bool {
    let layer = layer_id(h.state(), "Smart");
    match &h.state().session.active().unwrap().doc.layer(layer).unwrap().content {
        LayerContent::Smart(sm) => sm.filter_mask.is_some(),
        _ => panic!("not a smart object"),
    }
}

fn shows_thumb(h: &H) -> bool {
    thumb_on(h, "Smart", ROW, LayerPart::FilterMask).is_some()
}

#[test]
fn a_filter_mask_shows_its_thumbnail() {
    let h = setup();
    assert!(has_mask(&h), "the first filter brings a white mask");
    assert!(row_drawn(&h, ROW));
    assert!(shows_thumb(&h), "the row shows the mask's thumbnail");
}

#[test]
fn no_filter_mask_no_thumbnail() {
    let mut h = setup();
    run(&mut h, DELETE);
    assert!(!has_mask(&h));
    assert!(row_drawn(&h, ROW), "the eye and the label stay");
    assert!(!shows_thumb(&h), "no mask, no thumbnail");
}

#[test]
fn adding_the_mask_or_undoing_the_deletion_brings_the_thumbnail_back() {
    let mut h = setup();
    run(&mut h, DELETE);
    run(&mut h, ADD);
    assert!(has_mask(&h));
    assert!(shows_thumb(&h), "a mask added after the deletion shows its thumbnail");
    run(&mut h, DELETE);
    assert!(!shows_thumb(&h));
    run(&mut h, "edit.undo");
    assert!(has_mask(&h));
    assert!(shows_thumb(&h), "undo brings the mask and its thumbnail back");
}

#[test]
fn a_mask_that_is_off_keeps_its_thumbnail() {
    let mut h = setup();
    run(&mut h, "layer.smartFilter.disableFilterMask");
    assert!(has_mask(&h));
    assert!(shows_thumb(&h), "a disabled mask still shows its thumbnail");
}

/// Layer › Smart Filter › Add Filter Mask, as a click on the menu item does (`ui.menu.invoke`).
fn choose(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": id}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.run_steps(8);
}

/// With the thumbnail gone a mask can still be added and painted: the menu's Add Filter Mask adds one, targeted, its
/// thumbnail comes back, and a click on that thumbnail targets the mask again after the pixels were clicked.
#[test]
fn a_mask_can_still_be_added_and_targeted_by_clicks_after_the_thumbnail_is_gone() {
    let mut h = setup();
    run(&mut h, DELETE);
    assert!(!shows_thumb(&h), "no mask, no thumbnail");

    choose(&mut h, ADD);
    assert!(has_mask(&h), "the menu item adds a mask");
    assert!(shows_thumb(&h), "and its thumbnail comes back");
    assert!(h.state().filter_mask_targeted(), "the new mask is the edit target");
    assert_eq!(crate::canvas::paint_target(h.state()), json!("filterMask"));

    let pixels = crate::layers_panel_nodes::thumb(&h, "Smart", LayerPart::Pixels).center();
    crate::layers_panel_nodes::click(&mut h, pixels, egui::Modifiers::NONE);
    assert!(!h.state().filter_mask_targeted(), "a click on the layer's thumbnail targets its pixels");

    let mask = thumb_on(&h, "Smart", ROW, LayerPart::FilterMask).expect("the mask's thumbnail").center();
    crate::layers_panel_nodes::click(&mut h, mask, egui::Modifiers::NONE);
    assert!(h.state().filter_mask_targeted(), "a click on the mask's thumbnail targets the mask");
    assert_eq!(crate::canvas::paint_target(h.state()), json!("filterMask"), "painting goes to the mask");
}
