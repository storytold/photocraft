//! #31686: the Properties header of a pixel, type or smart object layer has a layer button and, while the layer has a
//! mask, a mask button. A click switches the page without changing the target; the mask page with the layer targeted
//! says that no mask is selected. Layers panel clicks are `LayersEvent`s sent through `apply_layers_events`.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::LayerPart;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

pub(super) type H = Harness<'static, Box<PhotocraftApp>>;

pub(super) const LAYER: &str = "Pixel Layer";
pub(super) const MASKS: &str = "Masks";
pub(super) const NO_MASK: &str = "No mask selected";
const REFINE: [&str; 3] = ["Select and Mask…", "Color Range…", "Invert"];

/// A 64 px document with one new pixel layer, active; its id.
pub(super) fn pixel_session() -> (photocraft_engine::Session, u64) {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let layer = session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    (session, layer)
}

/// The Properties panel alone over `session`, in the Pro theme, with the layer's pixels targeted.
pub(super) fn harness_of(session: photocraft_engine::Session) -> H {
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.background_jobs = false;
    app.ui.mask_target = false;
    app.ui.vector_mask_target = false;
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    frames(&mut h, 4);
    h
}

/// `n` frames as the app's frame runs them (see `mask_properties_tests::frames`).
pub(super) fn frames(h: &mut H, n: usize) {
    for _ in 0..n {
        let ctx = h.ctx.clone();
        h.state_mut().framework_before_input(&ctx);
        h.step();
        h.state_mut().framework_before_input(&ctx);
        crate::shortcuts::handle(h.state_mut(), &ctx);
    }
}

/// A plain click on `part` of `layer`'s row (`None`: its name) in the Layers panel, as the panel reports it.
pub(super) fn layers_click(h: &mut H, layer: u64, part: Option<LayerPart>) {
    send_layers_click(h, layer, part);
    frames(h, 4);
}

/// The same click, without a frame after it: the Properties panel is not drawn for it.
pub(super) fn send_layers_click(h: &mut H, layer: u64, part: Option<LayerPart>) {
    let ctx = h.ctx.clone();
    let event = LayersEvent::Select(LayerSelect::new(SelectionChange::Set(vec![LayerId(layer)]), part));
    crate::panels::layers_events::apply_layers_events(h.state_mut(), &ctx, vec![event]);
}

/// The names of the header's page buttons, in order, each with whether it is the pressed one.
pub(super) fn buttons(h: &H) -> Vec<(String, bool)> {
    h.query_all_by_role(Role::Tab).map(|n| (n.accesskit_node().label().unwrap_or_default(), n.accesskit_node().is_selected() == Some(true))).collect()
}

/// Clicks the header's page button named `name`.
pub(super) fn press(h: &mut H, name: &str) {
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().as_deref() == Some(name)).unwrap_or_else(|| panic!("no {name} button")).click();
    frames(h, 4);
}

pub(super) fn shows(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The mask targets: (layer mask, vector mask).
pub(super) fn targets(h: &H) -> (bool, bool) {
    (h.state().ui.mask_target, h.state().ui.vector_mask_target)
}

pub(super) fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The Density and Feather fields: (name, greyed, the value shown).
pub(super) fn fields(h: &H) -> Vec<(String, bool, String)> {
    h.query_all_by_role(Role::SpinButton)
        .map(|n| {
            let node = n.accesskit_node();
            (node.label().unwrap_or_default().trim_end_matches(':').to_owned(), node.is_disabled(), node.value().unwrap_or_default())
        })
        .filter(|(name, ..)| name == "Density" || name == "Feather")
        .collect()
}

/// The mask page with no mask selected: it says so, Density and Feather are empty and greyed, and so is the Refine row.
pub(super) fn assert_no_mask_selected(h: &H, what: &str) {
    assert!(shows(h, NO_MASK), "{what}: the page says that no mask is selected");
    let fields = fields(h);
    assert_eq!(fields.len(), 2, "{what}: Density and Feather, {fields:?}");
    for (name, greyed, value) in &fields {
        assert!(*greyed, "{what}: {name} is greyed");
        assert!(value.trim().is_empty(), "{what}: {name} is empty, not {value:?}");
    }
    for label in REFINE {
        let node = h.query_all_by_label(label).next().unwrap_or_else(|| panic!("{what}: no {label}"));
        assert!(node.accesskit_node().is_disabled(), "{what}: {label} is greyed");
    }
}

/// The live mask page: Density and Feather show a value and take input.
pub(super) fn assert_live_mask(h: &H, what: &str) {
    assert!(!shows(h, NO_MASK), "{what}: a mask is selected");
    let fields = fields(h);
    assert_eq!(fields.len(), 2, "{what}: Density and Feather, {fields:?}");
    for (name, greyed, value) in &fields {
        assert!(!*greyed && !value.trim().is_empty(), "{what}: {name} is live with a value, {fields:?}");
    }
}

/// The layer page of a pixel layer: its Transform, and no mask controls.
pub(super) fn assert_layer_page(h: &H, what: &str) {
    assert!(shows(h, "Transform"), "{what}: the layer's Transform");
    assert!(fields(h).is_empty() && !shows(h, NO_MASK), "{what}: no mask controls");
}

fn masked() -> (H, u64) {
    let (mut session, layer) = pixel_session();
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    (harness_of(session), layer)
}

#[test]
fn a_masked_layer_shows_both_page_buttons_and_a_plain_one_only_the_layer_button() {
    let (session, _) = pixel_session();
    let h = harness_of(session);
    assert_eq!(buttons(&h), [(LAYER.to_owned(), true)], "a layer without a mask has only the layer button, pressed");

    let (mut h, layer) = masked();
    assert_eq!(buttons(&h), [(LAYER.to_owned(), true), (MASKS.to_owned(), false)], "both buttons, the layer page's pressed");
    assert!(h.query_all_by_role(Role::TabList).any(|n| n.accesskit_node().label().as_deref() == Some("Properties pages")), "the strip is named");
    layers_click(&mut h, layer, Some(LayerPart::LayerMask));
    assert_eq!(buttons(&h), [(LAYER.to_owned(), false), (MASKS.to_owned(), true)], "the mask page's button is pressed while it shows");

    // Each button is an icon whose name is also its tooltip.
    for name in [LAYER, MASKS] {
        let tab = h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().as_deref() == Some(name)).unwrap();
        let at = tab.rect().center();
        h.hover_at(at);
        frames(&mut h, 90);
        let tips = h.query_all_by_role(Role::Tooltip).filter(|n| n.accesskit_node().label().as_deref() == Some(name)).count();
        assert_eq!(tips, 1, "the {name} button shows its name as a tooltip");
        h.hover_at(egui::pos2(790.0, 1590.0));
        frames(&mut h, 4);
    }
}

#[test]
fn a_page_button_switches_the_page_without_changing_the_target_or_history() {
    let (mut h, layer) = masked();
    let steps = history(&h);
    // The layer is the target.
    assert_layer_page(&h, "at first");
    press(&mut h, MASKS);
    assert!(fields(&h).len() == 2, "the mask button opens the mask page");
    assert_eq!(targets(&h), (false, false), "the layer stays the target");
    press(&mut h, LAYER);
    assert_layer_page(&h, "after the layer button");
    assert_eq!(targets(&h), (false, false));
    // The mask is the target.
    layers_click(&mut h, layer, Some(LayerPart::LayerMask));
    assert_eq!(targets(&h), (true, false));
    assert_live_mask(&h, "the mask targeted");
    press(&mut h, LAYER);
    assert_layer_page(&h, "the layer button while the mask is targeted");
    assert_eq!(targets(&h), (true, false), "the mask stays the target");
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"), "and a brush still paints on it");
    press(&mut h, MASKS);
    assert_live_mask(&h, "back on the mask page");
    assert_eq!(targets(&h), (true, false));
    assert_eq!(history(&h), steps, "no click added a history step");
}

#[test]
fn the_mask_page_with_the_layer_targeted_says_no_mask_is_selected_and_greys_its_controls() {
    let (mut h, _) = masked();
    let before = h.state().session.active().unwrap().doc.clone();
    press(&mut h, MASKS);
    assert_no_mask_selected(&h, "the layer targeted");
    // A greyed control takes no click.
    for label in REFINE {
        h.query_all_by_label(label).next().unwrap().click();
        frames(&mut h, 3);
    }
    let st = h.state().session.active().unwrap();
    let (was, now) =
        (before.layer(st.active_layer.unwrap()).unwrap().mask.clone().unwrap(), st.doc.layer(st.active_layer.unwrap()).unwrap().mask.clone().unwrap());
    assert_eq!((was.density, was.feather), (now.density, now.feather));
    assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "no dialog opened");
}

#[test]
fn a_mask_thumbnail_click_opens_a_live_mask_page() {
    let (mut h, layer) = masked();
    layers_click(&mut h, layer, Some(LayerPart::LayerMask));
    assert_live_mask(&h, "from the layer page");
    assert_eq!(buttons(&h).last(), Some(&(MASKS.to_owned(), true)));
    // From the no-mask state.
    layers_click(&mut h, layer, Some(LayerPart::Pixels));
    press(&mut h, MASKS);
    assert_no_mask_selected(&h, "the layer targeted");
    layers_click(&mut h, layer, Some(LayerPart::LayerMask));
    assert_live_mask(&h, "from the no-mask state");
    // The mask stays targeted while the layer button shows the layer page: the thumbnail opens the mask page again.
    press(&mut h, LAYER);
    assert_layer_page(&h, "the layer button");
    layers_click(&mut h, layer, Some(LayerPart::LayerMask));
    assert_live_mask(&h, "a click on the thumbnail of the mask targeted already");
    assert_eq!(targets(&h), (true, false));
}

/// Whether the header's row paints `name`, its kind caption: the caption is painted text beside the page buttons, not
/// a node of its own.
fn header_names(h: &H, name: &str) -> bool {
    fn walk(shape: &egui::Shape, row: egui::Rangef, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) if row.contains(text.visual_bounding_rect().center().y) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, row, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| walk(&clipped.shape, row, out)),
            _ => {}
        }
    }
    let row = h.query_all_by_role(Role::Tab).next().expect("a page button").rect().y_range();
    let mut painted = Vec::new();
    h.output().shapes.iter().for_each(|clipped| walk(&clipped.shape, row, &mut painted));
    painted.iter().any(|text| text == name)
}

#[test]
fn the_header_names_the_page_shown() {
    let (mut h, layer) = masked();
    assert!(header_names(&h, LAYER) && !header_names(&h, MASKS), "the layer page");
    press(&mut h, MASKS);
    assert!(header_names(&h, MASKS) && !header_names(&h, LAYER), "the mask page, opened by its button");
    press(&mut h, LAYER);
    assert!(header_names(&h, LAYER) && !header_names(&h, MASKS), "the layer page again");
    layers_click(&mut h, layer, Some(LayerPart::LayerMask));
    assert!(header_names(&h, MASKS) && !header_names(&h, LAYER), "the mask page, opened by the thumbnail");
}

#[test]
fn invert_layer_tabs_still_switch_and_get_no_page_buttons() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    if session.active().unwrap().doc.layer(id).unwrap().mask.is_none() {
        session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    let mut h = harness_of(session);
    assert_eq!(buttons(&h), [("Adjustment".to_owned(), true), ("Mask".to_owned(), false)], "the Invert layer's own two tabs");
    assert!(fields(&h).is_empty(), "the Adjustment page has no mask controls");
    press(&mut h, "Mask");
    assert_eq!(buttons(&h), [("Adjustment".to_owned(), false), ("Mask".to_owned(), true)]);
    assert_live_mask(&h, "the Invert layer's Mask tab");
    press(&mut h, "Adjustment");
    assert!(fields(&h).is_empty(), "back on Adjustment");
}

#[test]
fn unmeasured_layers_keep_todays_pages() {
    // A Curves layer with a mask: no page buttons, and the page follows the target.
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    if session.active().unwrap().doc.layer(id).unwrap().mask.is_none() {
        session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    let mut h = harness_of(session);
    assert!(buttons(&h).is_empty(), "a Curves layer has no page buttons");
    assert!(fields(&h).is_empty() && shows(&h, "Reset to defaults"), "its own controls");
    h.state_mut().ui.properties_layer = None;
    h.state_mut().ui.mask_target = true;
    frames(&mut h, 4);
    assert!(buttons(&h).is_empty());
    assert_live_mask(&h, "a Curves layer's targeted mask");

    // A group with a mask.
    let (mut session, _) = pixel_session();
    session.execute("layer.new.group", json!({})).unwrap();
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let mut h = harness_of(session);
    assert!(buttons(&h).is_empty(), "a group has no page buttons");
    assert!(fields(&h).is_empty());
    h.state_mut().ui.mask_target = true;
    frames(&mut h, 4);
    assert!(buttons(&h).is_empty());
    assert_live_mask(&h, "a group's targeted mask");

    // Two selected pixel layers, the active one masked.
    let (mut session, first) = pixel_session();
    let second = session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    session.execute("layer.select", json!({"layers": [first, second]})).unwrap();
    assert_eq!(session.active().unwrap().selected_layers().len(), 2);
    assert_eq!(session.active().unwrap().active_layer, Some(LayerId(second)), "the masked layer is the active one");
    let mut h = harness_of(session);
    assert!(buttons(&h).is_empty(), "several selected layers have no page buttons");
    assert!(fields(&h).is_empty());
    h.state_mut().ui.mask_target = true;
    frames(&mut h, 4);
    assert!(buttons(&h).is_empty());
    assert_live_mask(&h, "the active layer's targeted mask");

    // A shape layer: its path's Density and Feather stay on its own page.
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    session.execute("shape.create", json!({"kind": "rect", "rect": [16, 16, 32, 32]})).unwrap();
    let h = harness_of(session);
    assert!(buttons(&h).is_empty(), "a shape layer has no page buttons");

    // The Background: the Document properties.
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let h = harness_of(session);
    assert!(buttons(&h).is_empty() && shows(&h, "Canvas"), "the Background shows the Document properties without buttons");
}

#[test]
fn applying_or_deleting_the_mask_shows_the_layer_page_without_the_mask_button() {
    for command in ["layer.layerMask.apply", "layer.layerMask.delete"] {
        // From the live mask page, and from the mask page with no mask selected.
        for targeted in [true, false] {
            let what = format!("{command}, mask targeted: {targeted}");
            let (mut h, layer) = masked();
            if targeted {
                layers_click(&mut h, layer, Some(LayerPart::LayerMask));
                assert_live_mask(&h, &what);
            } else {
                press(&mut h, MASKS);
                assert_no_mask_selected(&h, &what);
            }
            h.state_mut().run(command, json!({})).unwrap();
            frames(&mut h, 4);
            assert_eq!(buttons(&h), [(LAYER.to_owned(), true)], "{what}: only the layer button is left");
            assert_layer_page(&h, &what);
            assert!(header_names(&h, LAYER), "{what}: the header names the layer page");
        }
    }
}

/// A mask thumbnail click on a layer without page buttons does not open the mask page of the layer shown before it.
#[test]
fn a_mask_thumbnail_click_on_a_group_leaves_the_other_layers_page_alone() {
    let (mut session, layer) = pixel_session();
    session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let group = session.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap();
    session.execute("layer.layerMask.revealAll", json!({"layer": group})).unwrap();
    session.execute("layer.select", json!({"layer": layer})).unwrap();
    let mut h = harness_of(session);
    assert_layer_page(&h, "the pixel layer");
    layers_click(&mut h, group, Some(LayerPart::LayerMask));
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(LayerId(group)));
    assert!(buttons(&h).is_empty(), "the group has no page buttons");
    assert_live_mask(&h, "the group's targeted mask");
    layers_click(&mut h, layer, Some(LayerPart::Pixels));
    assert_eq!(targets(&h), (false, false));
    assert_eq!(buttons(&h), [(LAYER.to_owned(), true), (MASKS.to_owned(), false)]);
    assert_layer_page(&h, "the pixel layer again");
}
