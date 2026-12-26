//! #14528: Image > Calculations' Mask... checkbox and its group (Source, Layer, Channel, Invert).
//!
//! "gray" (400 x 300, grayscale) is opened first and "target" (RGB 8 bit, 400 x 300, Background left half 200/100/50,
//! right half 50/150/250, an empty layer "Top", alpha channel "Alpha 1" white over (0,0)-(200,150)) second and active, so a default that
//! follows the active document differs from one that takes the first listed document.

use craft::ui::dialog::DialogId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const CALC: &str = "image.calculations";
const MASK_ON: &str = "__mask";
const MASK_INVERT: &str = "__maskInvert";

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 400, "height": 300, "mode": "gray", "background": "#000000", "name": "gray"}));
    run(&mut app, "file.new", json!({"width": 400, "height": 300, "background": "#c86432", "name": "target"}));
    run(&mut app, "select.rect", json!({"x": 200, "y": 0, "width": 200, "height": 300}));
    run(&mut app, "edit.fill", json!({"color": "#3296fa"}));
    run(&mut app, "select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 150}));
    run(&mut app, "select.saveSelection", json!({"name": "Alpha 1"}));
    run(&mut app, "select.deselect", json!({}));
    // A document of one layer lists no Merged entry; give "target" a second one, the Background staying targeted.
    run(&mut app, "layer.new.layer", json!({"name": "Top"}));
    run(&mut app, "layer.select", json!({"name": "Background"}));
    app.sync_views();
    app
}

fn index_of(app: &PhotocraftApp, name: &str) -> usize {
    app.session.documents().iter().position(|st| st.doc.name == name).unwrap_or_else(|| panic!("no document {name}"))
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, CALC, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    crate::dialogs::testing::show(app);
    id
}

fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("an open dialog")
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    crate::dialogs::testing::show(app);
}

/// The 8-bit value of the newest alpha channel at `(x, y)`.
fn result_at(app: &PhotocraftApp, x: i32, y: i32) -> u8 {
    let st = app.session.active().unwrap();
    (st.doc.channels.last().expect("a result channel").surface.pixel(x, y)[0] * 255.0).round() as u8
}

/// Opens the dialog, reads Red as Source 1 and Green as Source 2 under Normal, applies `edit` and OK.
fn ok_with(app: &mut PhotocraftApp, edit: impl FnOnce(&mut PhotocraftApp, DialogId)) {
    let d = open(app);
    set(app, d, "blending", json!("normal"));
    set(app, d, "source1Channel", json!("Red"));
    set(app, d, "source2Channel", json!("Green"));
    edit(app, d);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, d).unwrap();
}

#[test]
fn the_mask_group_is_off_by_default_and_sends_no_mask() {
    let mut app = documents();
    let d = open(&mut app);
    let shown = fields(&app, d);
    assert_eq!(shown[MASK_ON], false);
    for key in ["maskDocument", "maskLayer", "maskChannel", "maskInvert"] {
        assert!(shown.get(key).is_none(), "{key} is sent with Mask off: {shown}");
    }
    // Ticked, then unticked again: no mask either.
    set(&mut app, d, MASK_ON, json!(true));
    assert!(fields(&app, d).get("maskChannel").is_some());
    set(&mut app, d, MASK_ON, json!(false));
    assert!(fields(&app, d).get("maskChannel").is_none());
}

#[test]
fn ticking_mask_starts_at_the_active_document_merged_and_the_first_alpha_channel() {
    let mut app = documents();
    let d = open(&mut app);
    set(&mut app, d, MASK_ON, json!(true));
    let shown = fields(&app, d);
    let target = index_of(&app, "target");
    assert_ne!(target, 0, "the active document is not the first listed one");
    assert_eq!(shown["maskDocument"], target);
    assert_eq!(shown["maskLayer"], "merged");
    assert_eq!(shown["maskChannel"], "Alpha 1");
    assert!(shown.get("maskInvert").is_none(), "Invert is off");
}

#[test]
fn white_mask_areas_take_the_blend_and_black_ones_keep_source_2() {
    let mut app = documents();
    ok_with(&mut app, |app, d| set(app, d, MASK_ON, json!(true)));
    // Inside the mask's white rectangle: Source 1 (Red, 200); outside it: Source 2 (Green, 100 left, 150 right).
    assert_eq!(result_at(&app, 50, 50), 200);
    assert_eq!(result_at(&app, 300, 50), 150);
    assert_eq!(result_at(&app, 50, 200), 100);
}

#[test]
fn mask_invert_swaps_the_two_areas() {
    let mut app = documents();
    ok_with(&mut app, |app, d| {
        set(app, d, MASK_ON, json!(true));
        set(app, d, MASK_INVERT, json!(true));
    });
    // Source 1 where the mask is black, Source 2 where it is white.
    assert_eq!(result_at(&app, 50, 50), 100);
    assert_eq!(result_at(&app, 300, 50), 50);
    assert_eq!(result_at(&app, 50, 200), 200);
}

#[test]
fn ok_with_the_mask_off_matches_the_command_without_a_mask() {
    let mut app = documents();
    ok_with(&mut app, |_, _| {});
    let from_dialog = [(50, 50), (300, 50), (50, 200)].map(|(x, y)| result_at(&app, x, y));
    run(&mut app, "edit.undo", json!({}));
    run(&mut app, CALC, json!({"source1": {"channel": "Red"}, "source2": {"channel": "Green"}, "blending": "normal"}));
    let direct = [(50, 50), (300, 50), (50, 200)].map(|(x, y)| result_at(&app, x, y));
    assert_eq!(from_dialog, direct);
}

#[test]
fn the_mask_is_not_carried_to_the_next_opening() {
    let mut app = documents();
    ok_with(&mut app, |app, d| set(app, d, MASK_ON, json!(true)));
    let d = open(&mut app);
    assert_eq!(fields(&app, d)[MASK_ON], false);
}

#[test]
fn a_single_layer_document_still_starts_the_mask_at_merged() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 40, "height": 30, "background": "#c86432", "name": "one layer"}));
    app.sync_views();
    let d = open(&mut app);
    set(&mut app, d, MASK_ON, json!(true));
    assert_eq!(fields(&app, d)["maskLayer"], "merged", "Merged is the default for any document");
}

#[test]
fn the_preview_reads_the_mask_from_the_chosen_document() {
    let mut app = documents();
    let target = index_of(&app, "target");
    let params = json!({
        "source1": {"channel": "Red"}, "source2": {"channel": "Green"}, "blending": "normal",
        "maskDocument": target, "maskLayer": "merged", "maskChannel": "Alpha 1"
    });
    let docs: Vec<_> = app.session.documents().iter().map(|st| st.doc.clone()).collect();
    let preview = crate::dialogs::filter_dialog::preview_document_for_target(
        &docs[target],
        None,
        CALC,
        &params,
        1,
        None,
        photocraft_engine::channel_cmds::ChannelTarget::Composite,
        &docs,
        &Default::default(),
        None,
    )
    .expect("the preview runs with the mask's document");
    run(&mut app, CALC, params);
    for (x, y) in [(50, 50), (300, 50), (50, 200)] {
        let shown = (preview.channels.last().expect("a preview channel").surface.pixel(x, y)[0] * 255.0).round() as u8;
        assert_eq!(shown, result_at(&app, x, y), "the preview matches OK at ({x}, {y})");
    }
}

fn documents_with_distinct_masks() -> Box<PhotocraftApp> {
    let mut app = documents();
    let other = index_of(&app, "gray");
    assert!(app.session.set_active(other));
    run(&mut app, "select.rect", json!({"x": 200, "y": 150, "width": 200, "height": 150}));
    run(&mut app, "select.saveSelection", json!({"name": "Alpha 1"}));
    run(&mut app, "select.deselect", json!({}));
    let target = index_of(&app, "target");
    assert!(app.session.set_active(target));
    app.sync_views();
    app
}

fn open_with_mask(app: &mut PhotocraftApp, mask: usize) -> DialogId {
    let id = open(app);
    set(app, id, "blending", json!("normal"));
    set(app, id, "source1Channel", json!("Red"));
    set(app, id, "source2Channel", json!("Green"));
    set(app, id, MASK_ON, json!(true));
    set(app, id, "__maskSource", json!(mask.to_string()));
    assert_eq!(fields(app, id)["maskDocument"], mask);
    assert_eq!(fields(app, id)["maskChannel"], "Alpha 1");
    id
}

fn canvas_preview_samples(app: &mut PhotocraftApp) -> Option<[f32; 3]> {
    let ctx = app.ctx().clone();
    let active = app.session.active_index().unwrap();
    crate::canvas::ensure_filter_preview(app, active, &ctx)?;
    let picture = app.filter_preview.as_ref()?.result.as_ref()?;
    let plane = photocraft_compose::flatten(picture);
    let width = usize::try_from(picture.size.width).ok()?;
    let height = usize::try_from(picture.size.height).ok()?;
    Some([(width / 8, height / 6), (width * 3 / 4, height / 6), (width * 3 / 4, height * 2 / 3)].map(|(x, y)| plane.px[y * width + x][0]))
}

#[test]
fn reordering_tabs_keeps_the_original_mask_for_preview_and_ok() {
    let mut app = documents_with_distinct_masks();
    let target = index_of(&app, "target");
    let id = open_with_mask(&mut app, target);
    let before = canvas_preview_samples(&mut app).expect("the original mask previews");
    assert_eq!(app.session.move_document(target, 0), Some(0));
    assert_eq!(app.session.active_index(), Some(0));
    // Force the next canvas pass to calculate the preview against the new tab order.
    app.filter_preview = None;
    assert_eq!(canvas_preview_samples(&mut app), Some(before), "the mask is the chosen document, not the occupant of its old tab index");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).expect("the same mask is available on OK");
    let applied = [(50, 50), (300, 50), (300, 200)].map(|(x, y)| f32::from(result_at(&app, x, y)) / 255.0);
    assert!(before.iter().zip(applied).all(|(preview, actual)| (preview - actual).abs() <= 1.0 / 255.0));
}

#[test]
fn reopening_the_mask_document_refuses_preview_and_ok_without_changing_the_target() {
    let mut app = documents_with_distinct_masks();
    let mask = index_of(&app, "gray");
    let id = open_with_mask(&mut app, mask);
    assert!(canvas_preview_samples(&mut app).is_some());
    let original = app.session.documents()[mask].source();
    let closed = app.session.close(mask).unwrap();
    let replacement = app.session.add_document((*closed.doc).clone(), None);
    assert_eq!(app.session.documents()[replacement].doc.id, closed.doc.id);
    assert_ne!(app.session.documents()[replacement].source(), original);
    let target = index_of(&app, "target");
    assert!(app.session.set_active(target));
    let state = app.session.active().unwrap();
    let before = state.doc.clone();
    let history = state.history.entries().len();
    app.filter_preview = None;
    assert!(canvas_preview_samples(&mut app).is_none(), "a reopened tab is not the original mask instance");
    let ctx = app.ctx().clone();
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err());
    let after = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &after.doc));
    assert_eq!(after.history.entries().len(), history);
}

#[test]
fn changing_only_the_mask_channel_rejects_stale_canvas_frames() {
    let mut app = documents();
    app.background_jobs = false;
    run(&mut app, "select.rect", json!({"x": 200, "y": 150, "width": 200, "height": 150}));
    run(&mut app, "select.saveSelection", json!({"name": "Other Mask"}));
    run(&mut app, "select.deselect", json!({}));
    let target = index_of(&app, "target");
    let id = open_with_mask(&mut app, target);
    let first = canvas_preview_samples(&mut app).unwrap();
    let old = app.filter_preview.as_ref().unwrap().key.clone();
    set(&mut app, id, &format!("__maskChannel/{target}"), json!("Other Mask"));
    let second = canvas_preview_samples(&mut app).unwrap();
    let current = app.filter_preview.as_ref().unwrap().key.clone();
    assert_ne!(first, second, "the two mask channels produce different frames");
    assert_eq!(old.sources, current.sources, "only the channel, not the source or document revision, changed");
    assert!(!crate::canvas::filter_preview::same_target(&app, &old), "a completed frame of the previous mask must not be displayed");

    set(&mut app, id, "opacity", json!(65.0));
    assert!(canvas_preview_samples(&mut app).is_some());
    assert_ne!(current.params["opacity"], app.filter_preview.as_ref().unwrap().key.params["opacity"]);
    assert!(crate::canvas::filter_preview::same_target(&app, &current), "ordinary drags still reuse a frame of the same mask");
}
