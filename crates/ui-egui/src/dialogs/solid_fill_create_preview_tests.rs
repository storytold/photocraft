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

/// Building the copy doesn't apply the throwaway session's default preferences to the process: a setting the user
/// changed (multithreaded compositing off) stays as it was while the picker is open. The Layers panel option the copy
/// needs (no default mask on fill layers) still reaches it.
///
/// The setting is process-wide and other tests apply their own preferences while this one runs, so the check runs in a
/// child process of this test binary that runs only this test.
#[test]
fn the_copy_leaves_the_process_settings_alone() {
    const CHILD: &str = "PHOTOCRAFT_SOLID_FILL_PREFS_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "dialogs::solid_fill_ui::create_preview_tests::the_copy_leaves_the_process_settings_alone"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "isolated test failed: {status}");
        return;
    }
    let mut h = harness();
    let app = h.state_mut();
    app.session.edit_prefs(|p| {
        p.performance.multithreaded_compositing = false;
        p.dialogs.insert("ui.layersPanelOptions".into(), json!({"useDefaultMasksOnFillLayers": false}));
    });
    assert!(!photocraft_compose::multithreaded(), "the user's setting is applied");
    let (doc, _) = before(app);
    open_new(app).unwrap();
    prepare_creation(app);
    let masked = listed(app).and_then(|l| Some(l.doc.layer(added(&l.doc, &doc)?)?.mask.is_some()));
    assert_eq!(masked, Some(false), "the copy with the new layer is built, without a mask as the option says");
    assert!(!photocraft_compose::multithreaded(), "building the copy leaves multithreaded compositing off");
}

/// With Select › Isolate Layers on, the Layers panel lists the new layer, as a real creation adds it to the isolated
/// set; the session's set stays as it was for Cancel.
#[test]
fn isolated_layers_list_the_new_layer() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.isolateLayers", json!({"on": true})).unwrap();
    let (doc, state) = before(app);
    let isolated = app.session.active().unwrap().isolated_layers.clone();
    assert!(!isolated.is_empty(), "isolation is on");
    open_new(app).unwrap();
    prepare_creation(app);
    let listed = listed(app).unwrap();
    let layer = added(&listed.doc, &doc).unwrap();
    assert!(
        photocraft_engine::select_extra_cmds::isolation_shows(&listed.doc, &listed.isolated_layers, layer),
        "the new layer is listed under isolation: {:?}",
        listed.isolated_layers
    );
    assert_eq!(app.session.active().unwrap().isolated_layers, isolated, "the session's isolation is unchanged");
    assert_eq!(before(app).1, state);
    h.run_steps(4);
    assert!(h.query_all_by_label("Color Fill 1").next().is_some(), "the row is drawn in the Layers panel");
}

/// A copy the command refuses (the document went to Indexed Color under the open picker) is not built again on every
/// canvas and Layers pass, until the document or the picker changes.
#[test]
fn a_refused_copy_is_not_rebuilt_on_every_pass() {
    let mut h = harness();
    let app = h.state_mut();
    let dialog = open_new(app).unwrap();
    {
        let st = app.session.active_mut().unwrap();
        let mut doc = (*st.doc).clone();
        doc.mode = photocraft_doc::ColorMode::Indexed;
        *st.doc_mut() = Arc::new(doc);
    }
    let builds = || BUILDS.with(std::cell::Cell::get);
    let first = builds();
    prepare_creation(app);
    assert_eq!(builds(), first + 1, "the first pass tries once");
    assert!(listed(app).is_some_and(|l| Arc::ptr_eq(&l.doc, &app.session.active().unwrap().doc)), "nothing to list but the document");
    prepare_creation(app);
    let _ = display_doc(app, 0);
    assert_eq!(builds(), first + 1, "later passes don't try again");
    crate::dialogs::testing::cancel(app, dialog).unwrap();
    prepare_creation(app);
    let _ = display_doc(app, 0);
    assert!(app.solid_fill_preview.is_none(), "closing the picker forgets the refusal");
}

/// With a path selected in the Paths panel, OK makes it the new layer's vector mask, so the copy the canvas and the
/// Layers panel show has it too.
#[test]
fn a_selected_path_masks_the_copy_as_ok_masks_the_layer() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("path.set", json!({"path": {"subpaths": [{"closed": true, "knots": [[10, 10], [40, 10], [40, 30], [10, 30]]}]}})).unwrap();
    app.ui.selected_path = Some("work".into());
    let work = app.session.active().unwrap().doc.work_path.clone().unwrap();
    let (doc, state) = before(app);
    let dialog = open_new(app).unwrap();
    let (shown, _) = display_doc(app, 0).unwrap();
    let layer = added(&shown, &doc).unwrap();
    let previewed = shown.layer(layer).unwrap().clone();
    assert_eq!(previewed.vector_mask.as_ref().map(|v| &v.path), Some(&work), "the copy's layer has the selected path as its vector mask");
    assert_eq!(rgb_at(&shown, 20, 20), [255, 0, 0], "red inside the path");
    assert_eq!(rgb_at(&shown, 55, 40), [255, 255, 255], "the background shows outside it");
    let listed_layer = listed(app).unwrap().doc.layer(layer).cloned().unwrap();
    assert_eq!(listed_layer.vector_mask, previewed.vector_mask, "the Layers panel lists the same layer");
    assert_eq!(before(app).1, state);

    crate::dialogs::testing::confirm(app, dialog).unwrap();
    let st = app.session.active().unwrap();
    let made = st.doc.layer(added(&st.doc, &doc).unwrap()).unwrap();
    assert_eq!((&made.vector_mask, &made.mask), (&previewed.vector_mask, &previewed.mask), "OK adds the layer the canvas showed");
}

/// In a CMYK document, a colour picked without inks takes the inks OK stores: a remembered CMYK pick of that colour,
/// not the colour converted through the profile.
#[test]
fn a_remembered_cmyk_pick_shows_the_inks_ok_stores() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("image.mode.cmyk", json!({})).unwrap();
    let inks = [0.5, 0.0, 0.9, 0.1];
    app.session.tools.remember_cmyk([0.0, 1.0, 0.0], inks);
    let (doc, _) = before(app);
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    display_doc(app, 0).unwrap();
    // The fill the canvas draws, before the display conversion of the CMYK document.
    let previewed = app.solid_fill_preview.as_ref().and_then(|p| p.shown.as_ref()).unwrap().color;
    crate::dialogs::testing::confirm(app, dialog).unwrap();
    let st = app.session.active().unwrap();
    let made = &st.doc.layer(added(&st.doc, &doc).unwrap()).unwrap().content;
    let LayerContent::Fill(Fill::Solid(stored)) = made else { panic!("not a solid fill: {made:?}") };
    assert_eq!(stored.c, inks, "OK stores the remembered inks");
    assert_eq!(previewed, *stored, "the canvas showed the fill OK stores");
}

/// A floating piece moved before the picker opens: OK drops it first and masks the new layer with the moved selection,
/// so the copy is masked there too, while the session keeps the piece floating for Cancel.
#[test]
fn a_moved_floating_piece_masks_the_copy_where_ok_masks_the_layer() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 16})).unwrap();
    app.run("select.float", json!({"dx": 30, "dy": 0})).unwrap();
    let (doc, state) = before(app);
    let dialog = open_new(app).unwrap();
    testing::set_color(app, dialog, "#00ff00");
    let (shown, _) = display_doc(app, 0).unwrap();
    let layer = added(&shown, &doc).unwrap();
    assert_eq!(rgb_at(&shown, 34, 4), [0, 255, 0], "the fill shows inside the moved selection");
    assert_eq!(rgb_at(&shown, 4, 4), [255, 255, 255], "and not where the selection was before the move");
    let listed_doc = listed(app).unwrap().doc.clone();
    assert!(listed_doc.layer(layer).is_some(), "the Layers panel lists the new layer");
    assert_eq!(before(app).1, state, "the session keeps its selection and history while the picker is open");
    assert!(photocraft_engine::float_cmds::floating(app.session.active().unwrap()).is_some(), "the piece still floats for Cancel");

    crate::dialogs::testing::confirm(app, dialog).unwrap();
    let st = app.session.active().unwrap();
    assert!(added(&st.doc, &doc).is_some());
    let doc_after = st.doc.clone();
    assert_eq!(rgb_at(&doc_after, 34, 4), [0, 255, 0], "OK masks the layer at the moved selection, as the canvas showed");
    assert_eq!(rgb_at(&doc_after, 4, 4), [255, 255, 255]);
}

/// With the colour left as the picker opened (the foreground) and a CMYK pick of that colour remembered, the canvas
/// shows the fill OK stores. For the foreground's colour OK takes the foreground's own inks (none here), not the
/// remembered pick, so the preview of the opening colour is already right.
#[test]
fn an_unchanged_colour_shows_the_fill_ok_stores_in_cmyk() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("image.mode.cmyk", json!({})).unwrap();
    let fg = app.session.tools.foreground;
    app.session.tools.remember_cmyk([fg[0], fg[1], fg[2]], [0.0, 0.9, 0.8, 0.05]);
    let (doc, _) = before(app);
    let dialog = open_new(app).unwrap();
    display_doc(app, 0).unwrap();
    let previewed = app.solid_fill_preview.as_ref().and_then(|p| p.shown.as_ref()).unwrap().color;
    crate::dialogs::testing::confirm(app, dialog).unwrap();
    let st = app.session.active().unwrap();
    let made = &st.doc.layer(added(&st.doc, &doc).unwrap()).unwrap().content;
    let LayerContent::Fill(Fill::Solid(stored)) = made else { panic!("not a solid fill: {made:?}") };
    assert_eq!(previewed, *stored, "the canvas showed the fill OK stores");
}

/// The copy is added to its throwaway session without the linked-file stamps the document recorded, so building it
/// looks at no linked file on disk; the Layers panel's copy still carries them, as the document does.
#[test]
fn the_listed_copy_keeps_the_documents_linked_file_stamps() {
    let mut h = harness();
    let app = h.state_mut();
    app.session
        .edit("stamp", |doc, _| {
            doc.metadata.linked_stamps.insert("linked.psd".into(), (1, 2));
            Ok(())
        })
        .unwrap();
    let stamps = app.session.active().unwrap().doc.metadata.linked_stamps.clone();
    open_new(app).unwrap();
    prepare_creation(app);
    assert_eq!(listed(app).unwrap().doc.metadata.linked_stamps, stamps);
}
