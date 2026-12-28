//! #26629: while the picker of a new Solid Color fill is open, the canvas shows the new layer in the picked colour and
//! the Layers panel lists it in its opening colour. The session's document and history are untouched: Cancel and
//! Escape leave everything as before, OK adds the layer in one step.

use std::sync::Arc;

use craft::color_ui::ui::ColorPickerDialog;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Document, Fill, LayerContent, LayerId};
use serde_json::json;

use super::*;
use crate::color_picker_ui::testing;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A white 64x48 document with a layer "Other" above the background, the foreground red, and the panels that could
/// hide the Layers panel collapsed.
fn harness() -> H {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Other"})).unwrap();
    let mut h =
        Harness::builder().with_size(vec2(1440.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
        });
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.state_mut().run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    h.run_steps(8);
    h
}

/// What the session holds that the picker must leave alone.
#[derive(Debug, PartialEq)]
struct Before {
    layers: Vec<LayerId>,
    active: Option<LayerId>,
    selected: Vec<LayerId>,
    selection: bool,
    history: Vec<String>,
}

fn before(app: &PhotocraftApp) -> (Arc<Document>, Before) {
    let st = app.session.active().unwrap();
    let state = Before {
        layers: st.doc.layers.iter().map(|l| l.id).collect(),
        active: st.active_layer,
        selected: st.selected_layers().to_vec(),
        selection: st.doc.selection.is_some(),
        history: st.history.entries(),
    };
    (st.doc.clone(), state)
}

/// The layer `doc` has that `base` hasn't.
fn added(doc: &Document, base: &Document) -> Option<LayerId> {
    doc.layers.iter().map(|l| l.id).find(|id| base.layer(*id).is_none())
}

fn fill_rgb(doc: &Document, layer: LayerId) -> [u8; 3] {
    match doc.layer(layer).unwrap().content {
        LayerContent::Fill(Fill::Solid(c)) => {
            let [r, g, b, _] = c.to_rgba8();
            [r, g, b]
        }
        ref other => panic!("not a solid fill: {other:?}"),
    }
}

/// The composite colour of `doc` at `x`, `y`, 8-bit.
fn rgb_at(doc: &Document, x: i32, y: i32) -> [u8; 3] {
    let [r, g, b, _] = photocraft_compose::flatten(doc).get(x, y);
    [r, g, b].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[test]
fn the_canvas_shows_the_new_layer_and_follows_the_colour() {
    let mut h = harness();
    let app = h.state_mut();
    let (doc, state) = before(app);
    let dialog = open_new(app).expect("the creation picker opens");

    let (shown, key) = display_doc(app, 0).expect("the canvas shows a copy with the new layer while the picker is open");
    let layer = added(&shown, &doc).expect("the copy has the new layer");
    let new = shown.layer(layer).unwrap();
    assert_eq!(new.name, "Color Fill 1");
    assert_eq!(fill_rgb(&shown, layer), [255, 0, 0], "it starts in the foreground");
    assert!(new.mask.is_some(), "a white mask, as OK adds it");
    let order: Vec<LayerId> = shown.layers.iter().map(|l| l.id).collect();
    let other = state.active.unwrap();
    assert_eq!(order.iter().position(|id| *id == layer), order.iter().position(|id| *id == other).map(|i| i + 1), "above the active layer");

    testing::set_color(app, dialog, "#00ff00");
    let (green, green_key) = display_doc(app, 0).expect("still previewing");
    assert_ne!(key, green_key, "a new colour is a new canvas picture");
    assert_eq!(fill_rgb(&green, layer), [0, 255, 0], "the canvas follows the picked colour");
    assert_eq!(rgb_at(&green, 10, 10), [0, 255, 0], "the composite is green");

    assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "the session's document is not edited");
    assert_eq!(before(app).1, state, "nor its layers, selection or history");
}

#[test]
fn the_canvas_key_moves_with_the_creation_pickers_colour() {
    let mut h = harness();
    let app = h.state_mut();
    assert!(canvas_key(app).is_none());
    let dialog = open_new(app).unwrap();
    let opened = canvas_key(app).expect("the canvas version follows the creation picker");
    testing::set_color(app, dialog, "#00ff00");
    assert_ne!(canvas_key(app), Some(opened));
}

/// Unreadable scratch pixels refuse the command the copy is built with, and reading them again moves no revision: the
/// canvas and the Layers panel versions follow the read-error generation, so both show the layer once it can be built.
#[test]
fn the_versions_move_when_scratch_pixels_fail_or_read_again() {
    let mut h = harness();
    let app = h.state_mut();
    open_new(app).unwrap();
    let (canvas, panel) = (canvas_key(app).expect("followed by the canvas"), listed_key(app).expect("and by the Layers panel"));
    crate::scratch_reads::tests::simulate_read_error_transition();
    assert_ne!(canvas_key(app), Some(canvas));
    assert_ne!(listed_key(app), Some(panel));
}

/// The copy is built without the document's linked-file stamps, so that building it looks no file up on disk; what
/// the panel and the canvas get of it has them again.
#[test]
fn the_copy_keeps_the_linked_file_stamps() {
    let mut h = harness();
    let app = h.state_mut();
    Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).metadata.linked_stamps.insert("art.png".into(), (1, 2));
    let stamps = app.session.active().unwrap().doc.metadata.linked_stamps.clone();
    open_new(app).unwrap();
    prepare_creation(app);
    let st = listed(app).unwrap();
    assert!(!Arc::ptr_eq(&st.doc, &app.session.active().unwrap().doc), "the copy is listed");
    assert_eq!(st.doc.metadata.linked_stamps, stamps);
}

#[test]
fn the_new_layer_is_masked_by_the_selection() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    let (doc, state) = before(app);
    assert!(state.selection);
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    let (shown, _) = display_doc(app, 0).unwrap();
    let layer = added(&shown, &doc).unwrap();
    assert_eq!(rgb_at(&shown, 4, 4), [0, 255, 0], "inside the selection the fill shows");
    assert_eq!(rgb_at(&shown, 40, 40), [255, 255, 255], "outside it the mask hides the fill");
    assert!(shown.layer(layer).unwrap().mask.is_some());
    assert_eq!(before(app).1, state, "the session keeps its selection while the picker is open");
}

#[test]
fn the_layers_panel_lists_the_new_layer_in_its_opening_colour() {
    let mut h = harness();
    assert!(h.query_all_by_label("Color Fill 1").next().is_none(), "no fill layer before the picker opens");
    let app = h.state_mut();
    let (doc, state) = before(app);
    let version = crate::panels::region_versions::panel(app, "layers");
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    prepare_creation(app);
    assert_ne!(crate::panels::region_versions::panel(app, "layers"), version, "the Layers panel draws again");
    let listed = listed(app).expect("a document is open");
    let layer = added(&listed.doc, &doc).expect("the Layers panel lists the new layer");
    assert_eq!(listed.active_layer, Some(layer), "the new layer is the active row");
    assert_eq!(fill_rgb(&listed.doc, layer), [255, 0, 0], "its thumbnail keeps the opening colour until OK");
    let LayerContent::Fill(Fill::Solid(start)) = listed.doc.layer(layer).unwrap().content else { panic!() };
    assert_eq!(thumbnail_color(app, doc.id, layer, start), start);
    assert_eq!(before(app).1, state);

    h.run_steps(4);
    assert!(h.query_all_by_label("Color Fill 1").next().is_some(), "the row is drawn in the Layers panel");
    assert!(h.query_all_by_label("Other").next().is_some());
}

#[test]
fn cancel_leaves_the_document_and_history_as_before() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    let (doc, state) = before(app);
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    let _ = display_doc(app, 0);
    crate::dialogs::testing::cancel(app, dialog).unwrap();
    assert!(app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog).is_none());
    assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc));
    assert_eq!(before(app).1, state, "layers, active layer, selection and history as before");
    assert!(display_doc(app, 0).is_none(), "the canvas shows the document again");
    assert!(Arc::ptr_eq(&listed(app).unwrap().doc, &doc), "the Layers panel lists the document again");
    assert!(app.solid_fill_preview.is_none());
}

#[test]
fn escape_leaves_the_document_and_history_as_before() {
    let mut h = harness();
    let (doc, state) = before(h.state());
    let dialog = open_new(h.state_mut()).unwrap();
    testing::set_color(h.state_mut(), dialog, "#00ff00");
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    let app = h.state_mut();
    assert!(app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog).is_none(), "Escape closes the picker");
    assert!(Arc::ptr_eq(&doc, &app.session.active().unwrap().doc));
    assert_eq!(before(app).1, state);
    assert!(display_doc(app, 0).is_none());
}

#[test]
fn ok_adds_the_previewed_layer_in_one_step_and_undo_removes_it() {
    let mut h = harness();
    let app = h.state_mut();
    let (doc, state) = before(app);
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    let (shown, _) = display_doc(app, 0).unwrap();
    let previewed = shown.layer(added(&shown, &doc).unwrap()).unwrap().clone();
    crate::dialogs::testing::confirm(app, dialog).unwrap();

    let st = app.session.active().unwrap();
    let layer = added(&st.doc, &doc).expect("OK adds the layer");
    let made = st.doc.layer(layer).unwrap();
    assert_eq!((&made.name, &made.content, &made.mask), (&previewed.name, &previewed.content, &previewed.mask), "the layer the canvas showed");
    assert_eq!(st.active_layer, Some(layer));
    assert!(display_doc(app, 0).is_none());
    assert!(Arc::ptr_eq(&listed(app).unwrap().doc, &app.session.active().unwrap().doc));
    undo_once(app, &state);
}

/// One undo takes the document back to `state`.
fn undo_once(app: &mut PhotocraftApp, state: &Before) {
    app.run("edit.undo", json!({})).unwrap();
    let (_, now) = before(app);
    assert_eq!(now.layers, state.layers, "one undo removes the layer");
    assert_eq!(now.active, state.active);
}

/// Today's commit, pinned: OK records exactly one history state "New Color Fill Layer" with the picked colour.
#[test]
fn ok_records_one_history_state() {
    let mut h = harness();
    let app = h.state_mut();
    let (doc, state) = before(app);
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    crate::dialogs::testing::confirm(app, dialog).unwrap();
    let (now, after) = before(app);
    let mut history = state.history.clone();
    history.push("New Color Fill Layer".into());
    assert_eq!(after.history, history, "one state, named as today");
    let layer = added(&now, &doc).unwrap();
    assert_eq!(now.layer(layer).unwrap().name, "Color Fill 1");
    assert_eq!(fill_rgb(&now, layer), [0, 255, 0]);
    undo_once(app, &state);
}

/// Not measured (keeps today's behaviour): Properties and Channels read the session's document, which keeps its active
/// layer and layers while the picker is open, and their versions don't follow the picker's colour.
#[test]
fn properties_and_channels_keep_todays_behaviour() {
    let mut h = harness();
    let app = h.state_mut();
    let (doc, state) = before(app);
    let dialog = open_new(app).unwrap();
    let _ = display_doc(app, 0);
    let versions = |app: &PhotocraftApp| ["properties", "channels"].map(|id| crate::panels::region_versions::panel(app, id));
    let opened = versions(app);
    testing::set_color(app, dialog, "#00ff00");
    let _ = display_doc(app, 0);
    assert_eq!(versions(app), opened, "a colour change doesn't redraw Properties or Channels");
    let st = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc));
    assert_eq!(st.active_layer, state.active, "Properties still shows the active layer");
}

/// Fill Behind isn't part of #26629 and keeps today's behaviour: no canvas copy while its picker is open.
#[test]
fn fill_behind_keeps_todays_behaviour() {
    let mut h = harness();
    let app = h.state_mut();
    let (doc, state) = before(app);
    let dialog = open_fill_behind(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    assert!(display_doc(app, 0).is_none());
    assert!(canvas_key(app).is_none());
    assert!(Arc::ptr_eq(&listed(app).unwrap().doc, &doc));
    assert_eq!(before(app).1, state);
}

/// While layers are isolated (Select > Isolate Layers), the Layers panel lists only those: the new layer joins them in
/// the copy, as a layer an edit makes does, so its row shows. The session's isolation stays as it was.
#[test]
fn the_new_layer_is_listed_while_layers_are_isolated() {
    let mut h = harness();
    h.state_mut().run("select.isolateLayers", json!({"on": true})).unwrap();
    let isolated = h.state().session.active().unwrap().isolated_layers.clone();
    assert!(!isolated.is_empty(), "the active layer is isolated");
    h.run_steps(4);
    assert!(h.query_all_by_label("Color Fill 1").next().is_none());
    open_new(h.state_mut()).unwrap();
    h.run_steps(4);
    assert!(h.query_all_by_label("Color Fill 1").next().is_some(), "the new layer's row is listed with the isolated ones");
    assert_eq!(h.state().session.active().unwrap().isolated_layers, isolated, "the session's isolation is not edited");
}

/// Building the copy leaves the process-wide settings as the user's preferences set them: with saved Layers panel
/// options (which the copy's session takes over), compositing stays single-threaded as the user chose.
#[test]
fn building_the_copy_keeps_the_process_wide_settings() {
    // Every other test's harness applies its preferences to the process as it starts, compositing threads included, so
    // this runs in a process of its own.
    const CHILD: &str = "PHOTOCRAFT_SOLID_FILL_PREVIEW_PREFS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let name = concat!(module_path!(), "::building_the_copy_keeps_the_process_wide_settings");
        let name = name.split_once("::").expect("a module of the crate").1;
        let result = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", name]).env(CHILD, "1").output().unwrap();
        assert!(result.status.success(), "{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"), "the child must select this test");
        return;
    }
    let mut h = harness();
    let app = h.state_mut();
    app.session.edit_prefs(|p| {
        p.performance.multithreaded_compositing = false;
        p.dialogs.insert("ui.layersPanelOptions".into(), json!({"useDefaultMasksOnFillLayers": false}));
    });
    assert!(!photocraft_compose::multithreaded());
    let doc = app.session.active().unwrap().doc.clone();
    open_new(app).unwrap();
    let (shown, _) = display_doc(app, 0).expect("the copy is built");
    let layer = added(&shown, &doc).unwrap();
    assert!(shown.layer(layer).unwrap().mask.is_none(), "the copy follows the saved panel option: no default mask");
    assert!(!photocraft_compose::multithreaded(), "the user's compositing setting still holds");
}

/// The picker open, `hex` picked, the canvas copy read and OK pressed: each layer of the copy the canvas showed, and
/// the selection it had, against what OK left in the session.
fn previewed_and_made(app: &mut PhotocraftApp, hex: Option<&str>) -> (Arc<Document>, Arc<Document>) {
    let idx = app.session.active_index().unwrap();
    let dialog = open_new(app).expect("the creation picker opens");
    if let Some(hex) = hex {
        testing::set_color(app, dialog, hex);
    }
    let (shown, _) = display_doc(app, idx).expect("the canvas shows the copy");
    crate::dialogs::testing::confirm(app, dialog).unwrap();
    (shown, app.session.active().unwrap().doc.clone())
}

fn assert_same_layers(shown: &Document, made: &Document) {
    assert_eq!(shown.layers.len(), made.layers.len());
    for (a, b) in shown.layers.iter().zip(&made.layers) {
        assert_eq!((&a.name, &a.content, &a.mask, &a.vector_mask), (&b.name, &b.content, &b.mask, &b.vector_mask), "layer {}", b.name);
    }
}

/// A path selected in the Paths panel becomes the new layer's vector mask at OK (`PhotocraftApp::run` names it): the
/// copy is built with it too, so the canvas shows the shape and not a layer mask from the selection.
#[test]
fn the_new_layer_takes_the_selected_path_as_ok_does() {
    use photocraft_doc::vector::{Path, Subpath};
    let mut h = harness();
    let app = h.state_mut();
    let square = Path::new(vec![Subpath::polygon(&[(4.0, 4.0), (30.0, 4.0), (30.0, 30.0), (4.0, 30.0)])]);
    app.session
        .edit("path", |doc, _| {
            doc.work_path = Some(square);
            Ok(())
        })
        .unwrap();
    app.ui.selected_path = Some("work".into());
    let doc = app.session.active().unwrap().doc.clone();
    let (shown, made) = previewed_and_made(app, Some("#00ff00"));
    let layer = added(&shown, &doc).unwrap();
    assert!(shown.layer(layer).unwrap().vector_mask.is_some(), "the copy's layer is the shape");
    assert_ne!(rgb_at(&shown, 10, 10), rgb_at(&shown, 50, 40), "the fill shows inside the path only");
    assert_same_layers(&shown, &made);
}

/// In a CMYK document, OK gives a colour picked without inks the inks that colour was picked as before (here the
/// background's): the canvas shows those, not the ones the RGB converts to.
#[test]
fn a_colour_picked_as_inks_before_previews_with_those_inks() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "cmyk", "depth": 8, "background": "white"})).unwrap();
    let inks = [0.9, 0.1, 0.8, 0.05];
    app.run("tools.setColors", json!({"background": "#00ff00", "backgroundCmyk": inks})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let (shown, made) = previewed_and_made(app, Some("#00ff00"));
    let layer = added(&made, &doc).unwrap();
    let LayerContent::Fill(Fill::Solid(stored)) = made.layer(layer).unwrap().content else { panic!("a solid fill") };
    assert_eq!(stored.c, inks, "OK stores the remembered inks");
    assert_same_layers(&shown, &made);
}

/// A moved selection floats until the next command, and OK's command drops it first: the copy is the document with
/// the piece dropped, so the moved pixels stay where the canvas showed them and the fill is masked by the moved outline.
#[test]
fn a_floating_selection_previews_as_dropped() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    app.run("edit.fillForeground", json!({})).unwrap();
    app.run("select.float", json!({"dx": 30, "dy": 20})).unwrap();
    let st = app.session.active().unwrap();
    assert!(photocraft_engine::float_cmds::floating(st).is_some(), "the piece floats while the picker opens");
    let (doc, history) = (st.doc.clone(), st.history.entries());
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    let (shown, _) = display_doc(app, 0).unwrap();
    assert_eq!(rgb_at(&shown, 34, 24), [0, 255, 0], "the fill shows where the selection moved to");
    assert_eq!(rgb_at(&shown, 4, 4), [255, 255, 255], "and not where it was cut, which the piece left empty");
    let st = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc) && st.history.entries() == history, "the session is not edited");
    assert!(photocraft_engine::float_cmds::floating(st).is_some(), "and its piece still floats");
    crate::dialogs::testing::confirm(app, dialog).unwrap();
    assert_same_layers(&shown, &app.session.active().unwrap().doc);
}

/// With Only Web Colors remembered on, the picker snaps its opening colour on its first pass. A copy built before that
/// pass is built again, so the listed row shows the colour OK adds, and the Layers panel draws again.
#[test]
fn the_listed_layer_follows_the_snapped_opening_colour() {
    let mut h = harness();
    let app = h.state_mut();
    let mut memory = craft::color_ui::ui::ColorPickerMemory::default();
    memory.web_colors = true;
    craft::settings::Remembered::<craft::color_ui::ui::ColorPickerMemory>::new("colorPicker.memory").store(app.framework.host(), &memory);
    app.run("tools.setColors", json!({"foreground": "#f21405"})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let dialog = open_new(app).unwrap();
    prepare_creation(app);
    let raw = fill_rgb(&listed(app).unwrap().doc, added(&listed(app).unwrap().doc, &doc).unwrap());
    let version = crate::panels::region_versions::panel(app, "layers");
    h.run_steps(4);
    let app = h.state_mut();
    let opening = app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog).and_then(|d| d.opening()).expect("still open");
    let snapped = opening.color.to_rgb_array().map(|c| (c * 255.0).round() as u8);
    assert_ne!(raw, snapped, "the picker snapped its opening colour");
    assert_ne!(crate::panels::region_versions::panel(app, "layers"), version, "the Layers panel draws again");
    prepare_creation(app);
    let listed = listed(app).unwrap();
    assert_eq!(fill_rgb(&listed.doc, added(&listed.doc, &doc).unwrap()), snapped, "the row shows the colour OK adds");
}
