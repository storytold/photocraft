//! The Color Table dialog's live Preview (#14368): a Preview box, on at every open, that shows the
//! pending table on the canvas while the dialog is open; off, the canvas shows the document's own
//! table; Cancel leaves the document and its history unchanged. The canvas side is read through
//! the entry point the canvas pass uses (`ensure_filter_preview`), computed inline (no worker
//! thread) so each pass is deterministic.

use crate::PhotocraftApp;
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use serde_json::{Value, json};

const COMMAND: &str = "image.mode.colorTable";

/// The measured test document: four 2x2 bars, red, green, blue and yellow, as an Indexed Color image.
fn bars_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 8, "height": 2, "background": "white"})).expect("a document");
    app.session
        .edit("Bars", |doc, active| {
            let format = doc.pixel_format();
            let surface = doc.layer_mut(active.expect("a layer")).expect("the layer").surface_mut().expect("pixels");
            for (i, rgb) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0]].into_iter().enumerate() {
                let x = 2 * i as i32;
                surface.fill_rect(photocraft_geom::Rect::new(x, 0, x + 2, 2), &photocraft_raster::from_rgba(&format, [rgb[0], rgb[1], rgb[2], 1.0]));
            }
            Ok(())
        })
        .expect("paint the bars");
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).expect("Indexed Color");
    app.sync_views();
    app
}

/// Image › Mode › Color Table… as its menu item opens it, then the first pass that loads the form.
fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).expect("the command opens its dialog");
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("a parameter dialog is open");
    assert_eq!(dialog.key(), Some(COMMAND), "the open form is the Color Table dialog");
    dialog.id()
}

fn previewing(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").is_previewing()
}

fn set_field(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|error| panic!("the Color Table form takes {key}: {error}"));
}

/// The document the canvas shows from the open dialog's preview, or None while it shows the document.
fn previewed(app: &mut PhotocraftApp) -> Option<photocraft_doc::Document> {
    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(app, 0, &ctx)?;
    app.filter_preview.as_ref().and_then(|preview| preview.result.clone()).map(|doc| (*doc).clone())
}

/// Every pixel of `doc`'s composite as 8-bit RGB.
fn pixels(doc: &photocraft_doc::Document) -> Vec<[u8; 3]> {
    photocraft_compose::flatten(doc).px.iter().map(|p| [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

/// The left pixel of each bar.
fn bars(doc: &photocraft_doc::Document) -> Vec<[u8; 3]> {
    pixels(doc).into_iter().step_by(2).take(4).collect()
}

#[test]
fn the_color_table_dialog_has_a_preview_box_on_while_it_opens() {
    let mut app = bars_app();
    let id = open(&mut app);
    assert!(previewing(&app, id), "the Color Table dialog has a Preview box, on while it opens");
}

#[test]
fn preview_sits_below_load_and_save_in_the_side_column() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let app = bars_app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(5);

    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let load = h.get_by_role_and_label(Role::Button, "Load…").rect();
    let save = h.get_by_role_and_label(Role::Button, "Save…").rect();
    let preview = h.get_by_role_and_label(Role::CheckBox, "Preview").rect();
    assert!(ok.max.y <= load.min.y && load.max.y <= save.min.y && save.max.y <= preview.min.y);
}

/// The measured reference: Black Body turns the four bars near-black at once, before OK.
#[test]
fn a_table_choice_shows_on_the_canvas_at_once() {
    let mut app = bars_app();
    let before = bars(&app.session.active().expect("a document").doc);
    assert_eq!(before, vec![[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]]);
    let id = open(&mut app);
    set_field(&mut app, id, "table", json!("blackBody"));
    let shown = previewed(&mut app).expect("with Preview on the canvas shows the pending table");
    for bar in bars(&shown) {
        assert!(bar.iter().all(|c| *c < 64), "Black Body turns every bar near-black: {:?}", bars(&shown));
    }
    assert_eq!(bars(&app.session.active().expect("a document").doc), before, "the preview does not commit");
}

/// Load… fills the pending table (as `color_table_ui::footer_action` does after the picker), and
/// the canvas shows the loaded colours at once.
#[test]
fn a_loaded_table_shows_on_the_canvas_at_once() {
    let mut app = bars_app();
    let id = open(&mut app);
    let table = app.session.active().expect("a document").doc.color_table.clone().expect("an indexed table");
    let loaded: Vec<String> = table.colors.iter().map(|[r, g, b]| format!("#{:02x}{:02x}{:02x}", 255 - r, 255 - g, 255 - b)).collect();
    {
        let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).expect("the dialog is open");
        dialog.set_field("table", FieldValue::Text("custom".into()));
        dialog.set_field("colors", FieldValue::List(loaded.into_iter().map(FieldValue::Text).collect()));
    }
    let shown = previewed(&mut app).expect("with Preview on the canvas shows the loaded table");
    assert_eq!(bars(&shown), vec![[0, 255, 255], [255, 0, 255], [255, 255, 0], [0, 0, 255]], "every bar takes its loaded (inverted) entry");
}

/// Alt+P switches the canvas between the current and pending tables.
#[test]
fn alt_p_toggles_color_table_preview_on_the_canvas() {
    let mut app = bars_app();
    let id = open(&mut app);
    set_field(&mut app, id, "table", json!("blackBody"));
    assert!(previewed(&mut app).is_some(), "the preview shows while the box is on");
    crate::canvas::testing::key(&mut app, egui::Key::P, egui::Modifiers::ALT);
    assert!(!previewing(&app, id), "Alt+P turns the box off");
    assert!(previewed(&mut app).is_none(), "with the box off the canvas shows the document");
    let (shown, key) = crate::canvas::display_doc(&mut app, 0);
    assert_eq!(key, 0, "the canvas draws the document, not a preview");
    assert_eq!(bars(&shown), vec![[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]], "the document's own table");
    crate::canvas::testing::key(&mut app, egui::Key::P, egui::Modifiers::ALT);
    assert!(previewing(&app, id), "Alt+P turns the box back on");
    assert!(previewed(&mut app).is_some(), "the pending table shows again");
}

/// Opening the dialog, computing a preview and Cancel leave the pixels, the table and the history as
/// they were before the dialog opened.
#[test]
fn cancel_leaves_the_document_and_its_history_unchanged() {
    let mut app = bars_app();
    let (pixels_before, table, history, revision) = {
        let st = app.session.active().expect("a document");
        (pixels(&st.doc), st.doc.color_table.clone(), st.history.entries(), st.revision)
    };
    let id = open(&mut app);
    set_field(&mut app, id, "table", json!("spectrum"));
    assert!(previewed(&mut app).is_some(), "a preview was computed before Cancel");
    crate::dialogs::testing::cancel(&mut app, id).expect("Cancel answers the dialog");
    let st = app.session.active().expect("the document is still open");
    assert_eq!(pixels(&st.doc), pixels_before, "the pixels are unchanged");
    assert_eq!(st.doc.color_table, table, "the table is unchanged");
    assert_eq!(st.history.entries(), history, "no history step");
    assert_eq!(st.revision, revision, "the document did not change");
    assert!(previewed(&mut app).is_none(), "the closed dialog shows nothing on the canvas");
}

/// The box is on at every open, also after it was cleared and the dialog cancelled.
#[test]
fn the_preview_box_is_on_again_after_it_was_cleared_and_the_dialog_cancelled() {
    let mut app = bars_app();
    let id = open(&mut app);
    set_field(&mut app, id, "preview", json!(false));
    assert!(!previewing(&app, id));
    crate::dialogs::testing::cancel(&mut app, id).expect("Cancel answers the dialog");
    let id = open(&mut app);
    assert!(previewing(&app, id), "the box is on again at the next open");
    // And after an OK with the box cleared.
    set_field(&mut app, id, "preview", json!(false));
    crate::dialogs::testing::confirm(&mut app, id).expect("OK runs the command");
    let id = open(&mut app);
    assert!(previewing(&app, id), "the box is on again after an OK with it cleared");
}

/// OK still makes one "Color Table" step, with the pixels the preview showed.
#[test]
fn ok_writes_one_color_table_step_with_the_previewed_pixels() {
    let mut app = bars_app();
    let id = open(&mut app);
    set_field(&mut app, id, "table", json!("blackBody"));
    let shown = pixels(&previewed(&mut app).expect("the preview stands before OK"));
    let history = app.session.active().expect("a document").history.entries();
    crate::dialogs::testing::confirm(&mut app, id).expect("OK runs the command");
    let st = app.session.active().expect("the document is open");
    assert_eq!(st.history.entries().len(), history.len() + 1, "exactly one history step");
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Color Table"));
    assert_eq!(pixels(&st.doc), shown, "OK writes what the preview showed");
}
