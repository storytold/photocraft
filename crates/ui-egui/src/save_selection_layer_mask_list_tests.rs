//! #31817: the Channel list of Select › Save Selection starts with the active layer's mask, then a separator, the
//! alpha channels and New. Without a mask on the layer only the first operation can be chosen; with one, the other
//! three can, and the first replaces the mask.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use photocraft_color::PixelFormat;
use photocraft_doc::{Adjustment, Group, Layer, LayerContent, LayerMask, ShapeLayer, SmartObject, SmartSource, TextLayer};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const SAVE: &str = "select.saveSelection";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 32×32 document with a Background, an alpha channel "Keep" and a 10×10 selection.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run(SAVE, json!({"name": "Keep"})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    app
}

/// Puts `layer` on top and makes it the active one.
fn add(app: &mut PhotocraftApp, layer: Layer) {
    let id = layer.id;
    app.session
        .edit("layer", |doc, active| {
            doc.layers.push(layer);
            *active = Some(id);
            Ok(())
        })
        .unwrap();
    app.sync_views();
}

fn pixels(name: &str) -> Layer {
    Layer::new(name, LayerContent::Raster(Surface::new(PixelFormat::RGBA8)))
}

/// A mask that hides everything but the top-left 4×4 pixels.
fn small_mask() -> LayerMask {
    let mut surface = Surface::new(PixelFormat::GRAY8);
    surface.fill_rect(Rect::new(0, 0, 4, 4), &[1.0]);
    LayerMask { surface, ..LayerMask::reveal_all() }
}

fn harness(app: Box<PhotocraftApp>) -> H {
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, SAVE, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    dialog
}

fn field(h: &H, dialog: DialogId, key: &str) -> Option<Value> {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?;
    serde_json::to_value(form.fields()).ok()?.get(key).cloned()
}

fn set(h: &mut H, dialog: DialogId, key: &str, value: &str) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let reply = h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, key, json!(value)).map_err(|e| format!("{e:?}"));
    h.run_steps(4);
    reply
}

/// Opens the dropdown labelled `label` and returns its entries from top to bottom: `―` where a separator sits, and
/// a greyed entry in brackets.
fn list(h: &mut H, label: &str) -> Vec<String> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("a {label} dropdown"))
        .click();
    h.run_steps(3);
    let mut entries: Vec<(f32, String)> = h
        .query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| {
            let node = n.accesskit_node();
            let text = match (node.role() == Role::ListBoxOption, node.label().unwrap_or_default()) {
                (false, _) => "―".to_owned(),
                (true, label) if node.is_disabled() => format!("[{label}]"),
                (true, label) => label,
            };
            (n.rect().min.y, text)
        })
        .collect();
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    entries.into_iter().map(|(_, text)| text).collect()
}

/// The Channel list of the dialog opened over `app`.
fn channel_list(app: Box<PhotocraftApp>) -> Vec<String> {
    let mut h = harness(app);
    open(&mut h);
    list(&mut h, "Channel")
}

/// The Operation list with `channel` chosen.
fn operations(app: Box<PhotocraftApp>, channel: &str) -> (Vec<String>, Option<Value>) {
    let mut h = harness(app);
    let dialog = open(&mut h);
    set(&mut h, dialog, "channel", channel).unwrap();
    let operation = field(&h, dialog, "operation");
    (list(&mut h, "Operation"), operation)
}

#[test]
fn the_list_starts_with_the_active_layers_mask_then_a_separator() {
    let group = Group { children: vec![pixels("Inside")], expanded: true, artboard: None, frame_stroke: None };
    let smart = SmartObject::new(SmartSource::Linked { path: "photo.psd".into() }, Affine::IDENTITY, None);
    let mut locked = pixels("Locked");
    locked.locks.all = true;
    for layer in [
        pixels("Layer 1"),
        Layer { mask: Some(small_mask()), ..pixels("Masked") },
        Layer::new("Type", LayerContent::Text(TextLayer::default())),
        Layer::new("Rectangle 1", LayerContent::Shape(ShapeLayer::default())),
        Layer::new("Invert 1", LayerContent::Adjustment(Adjustment::Invert)),
        Layer::new("Group 1", LayerContent::Group(group)),
        Layer::new("Photo", LayerContent::Smart(smart)),
        locked,
        Layer { visible: false, ..pixels("Hidden") },
    ] {
        let name = layer.name.clone();
        let mut app = app();
        add(&mut app, layer);
        let mut h = harness(app);
        let dialog = open(&mut h);
        assert_eq!(field(&h, dialog, "channel"), Some(json!("new")), "{name}: New stays preselected");
        assert_eq!(list(&mut h, "Channel"), [format!("{name} Mask").as_str(), "―", "Keep", "New"], "{name}");
    }
}

/// The Background has no mask entry. An artboard and a layer with a vector mask were not measured: none either.
#[test]
fn the_background_has_no_mask_entry_and_no_separator() {
    assert_eq!(channel_list(app()), ["Keep", "New"], "the Background");

    let board = photocraft_doc::Artboard { rect: Rect::new(0, 0, 32, 32), background: Default::default(), preset: String::new() };
    let group = Group { children: vec![pixels("Inside")], expanded: true, artboard: Some(board), frame_stroke: None };
    let mut on_artboard = app();
    add(&mut on_artboard, Layer::new("Artboard 1", LayerContent::Group(group)));
    assert_eq!(channel_list(on_artboard), ["Keep", "New"], "an artboard");

    let mut with_vector_mask = app();
    add(&mut with_vector_mask, Layer { vector_mask: Some(photocraft_doc::VectorMask::new(Default::default())), ..pixels("Layer 1") });
    assert_eq!(channel_list(with_vector_mask), ["Keep", "New"], "a layer with a vector mask");
}

#[test]
fn several_selected_layers_offer_the_active_ones_mask() {
    let mut app = app();
    add(&mut app, pixels("First"));
    let first = app.session.active().unwrap().active_layer.unwrap();
    add(&mut app, pixels("Second"));
    app.run("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
    app.sync_views();
    let st = app.session.active().unwrap();
    assert_eq!(st.selected_layers().len(), 2, "two layers are selected");
    let active = st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone();
    assert_eq!(channel_list(app), [format!("{active} Mask").as_str(), "―", "Keep", "New"]);
}

#[test]
fn without_a_mask_only_the_first_operation_is_available() {
    let mut app = app();
    add(&mut app, pixels("Layer 1"));
    let (list, operation) = operations(app, "mask");
    assert_eq!(list, ["New", "[Replace]", "[Add]", "[Subtract]", "[Intersect]"]);
    assert_eq!(operation, Some(json!("new")));
}

/// An operation chosen for another destination does not stay when the mask entry cannot take it.
#[test]
fn without_a_mask_an_operation_chosen_before_goes_back_to_the_first() {
    let mut app = app();
    add(&mut app, pixels("Layer 1"));
    let mut h = harness(app);
    let dialog = open(&mut h);
    set(&mut h, dialog, "channel", "Keep").unwrap();
    set(&mut h, dialog, "operation", "subtract").unwrap();
    set(&mut h, dialog, "channel", "mask").unwrap();
    assert_eq!(field(&h, dialog, "operation"), Some(json!("new")));
    assert!(set(&mut h, dialog, "operation", "add").is_err(), "a greyed operation is not taken");
    assert_eq!(field(&h, dialog, "operation"), Some(json!("new")));
}

#[test]
fn with_a_mask_all_four_operations_are_available() {
    let mut app = app();
    add(&mut app, Layer { mask: Some(small_mask()), ..pixels("Layer 1") });
    let (list, operation) = operations(app, "mask");
    assert_eq!(list, ["[New]", "Replace", "Add", "Subtract", "Intersect"], "the first operation replaces the mask");
    assert_eq!(operation, Some(json!("replace")));
}

/// The other destinations keep every operation, also after the mask entry was chosen.
#[test]
fn the_other_destinations_keep_every_operation() {
    let mut app = app();
    add(&mut app, pixels("Layer 1"));
    let mut h = harness(app);
    let dialog = open(&mut h);
    set(&mut h, dialog, "channel", "mask").unwrap();
    set(&mut h, dialog, "channel", "Keep").unwrap();
    assert_eq!(list(&mut h, "Operation"), ["New", "Replace", "Add", "Subtract", "Intersect"]);
}

#[test]
fn ok_on_the_mask_entry_adds_a_linked_mask_and_keeps_the_selection() {
    let mut app = app();
    add(&mut app, pixels("Layer 1"));
    let mut h = harness(app);
    let dialog = open(&mut h);
    set(&mut h, dialog, "channel", "mask").unwrap();
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().expect("a mask");
    assert!(mask.linked);
    assert_eq!((mask.surface.pixel(5, 5)[0], mask.surface.pixel(20, 20)[0]), (1.0, 0.0), "white inside the selection");
    assert!(st.doc.selection.is_some(), "the selection stays");
    assert_eq!(st.doc.channels.len(), 1, "no channel is added");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Save Selection"));
}

#[test]
fn ok_on_the_mask_entry_combines_with_the_mask() {
    // What the mask holds where only the old mask was white, where only the selection is, and where both are.
    for (operation, want) in [("replace", (0.0, 1.0, 1.0)), ("add", (1.0, 1.0, 1.0)), ("intersect", (0.0, 0.0, 1.0)), ("subtract", (1.0, 0.0, 0.0))] {
        let mut app = app();
        // The mask holds (0,0)-(4,4), the selection (2,2)-(12,12).
        add(&mut app, Layer { mask: Some(small_mask()), ..pixels("Layer 1") });
        let mut h = harness(app);
        let dialog = open(&mut h);
        set(&mut h, dialog, "channel", "mask").unwrap();
        set(&mut h, dialog, "operation", operation).unwrap();
        let ctx = h.ctx.clone();
        crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
        h.run_steps(3);
        let st = h.state().session.active().unwrap();
        let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().expect("a mask");
        assert_eq!((mask.surface.pixel(0, 0)[0], mask.surface.pixel(8, 8)[0], mask.surface.pixel(3, 3)[0]), want, "{operation}");
    }
}

/// An alpha channel named `mask` keeps an entry of its own next to the layer's mask, and is the one saved into.
#[test]
fn an_alpha_channel_named_mask_stays_its_own_entry() {
    let mut app = app();
    app.run(SAVE, json!({"name": "mask"})).unwrap();
    add(&mut app, pixels("Layer 1"));
    let mut h = harness(app);
    let dialog = open(&mut h);
    assert_eq!(list(&mut h, "Channel"), ["Layer 1 Mask", "―", "Keep", "mask", "New"]);
    set(&mut h, dialog, "channel", "alpha#1").unwrap();
    set(&mut h, dialog, "operation", "replace").unwrap();
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(st.active_layer.unwrap()).unwrap().mask.is_none(), "the layer gets no mask");
    assert_eq!(st.doc.channels.len(), 2);
    assert_eq!((st.doc.channels[1].surface.pixel(5, 5)[0], st.doc.channels[1].surface.pixel(20, 20)[0]), (1.0, 0.0), "the channel is replaced");
}

/// Without the mask entry an alpha channel named `mask` is listed under its name as before, with every operation.
#[test]
fn on_the_background_an_alpha_channel_named_mask_takes_every_operation() {
    let mut app = app();
    app.run(SAVE, json!({"name": "mask"})).unwrap();
    app.sync_views();
    let (list, _) = operations(app, "mask");
    assert_eq!(list, ["New", "Replace", "Add", "Subtract", "Intersect"]);
}
