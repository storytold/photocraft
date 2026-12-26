//! The Color Table dialog's live Preview (#14368): a Preview box, on at every open, that shows the
//! pending table on the canvas while the dialog is open; off, the canvas shows the document's own
//! table; Cancel leaves the document and its history unchanged. The canvas side is read through
//! the entry point the canvas pass uses (`ensure_filter_preview`), computed inline (no worker
//! thread) so each pass is deterministic.

use crate::PhotocraftApp;
use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, StackDialog};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use std::sync::Arc;

const COMMAND: &str = "image.mode.colorTable";

/// The measured test document: four 2x2 bars, red, green, blue and yellow, as an Indexed Color image.
fn bars_app() -> Box<PhotocraftApp> {
    bars_app_with(crate::Services::default())
}

/// [`bars_app`] over `services`.
fn bars_app_with(services: crate::Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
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

/// An Indexed Color document whose table has a transparent entry: two bars and a clear pixel.
fn transparent_bars_app(services: crate::Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.background_jobs = false;
    app.run("file.new", json!({"width": 4, "height": 2, "depth": 32, "background": "transparent"})).expect("a document");
    app.session
        .edit("Bars", |doc, active| {
            let format = doc.pixel_format();
            let surface = doc.layer_mut(active.expect("a layer")).expect("the layer").surface_mut().expect("pixels");
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 2, 2), &photocraft_raster::from_rgba(&format, [1.0, 0.0, 0.0, 1.0]));
            Ok(())
        })
        .expect("paint the bar");
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).expect("Indexed Color");
    assert!(app.session.active().expect("a document").doc.color_table.as_ref().expect("a table").transparent.is_some(), "the document has a transparent entry");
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

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app drawn through `dialogs::run`, as the window shows its dialogs.
fn harness(app: Box<PhotocraftApp>) -> H {
    let h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn fields_of(app: &PhotocraftApp, id: DialogId) -> DialogFields {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields().clone()
}

/// The dialog's values as the command's params.
fn params_of(app: &PhotocraftApp, id: DialogId) -> Value {
    crate::filter_dialog::command_params(COMMAND, &fields_of(app, id))
}

/// Image › Mode › Color Table… opened over the harness, then the pass that loads the form.
fn opened(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).expect("the command opens its dialog");
    h.run_steps(4);
    let id = h.state().framework.dialogs.get::<HostedParamDialog>().map(StackDialog::id).expect("a parameter dialog is open");
    h.run_steps(3);
    id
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
    use egui_kittest::kittest::Queryable;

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

/// #24019: Load… then a preset picked after it, through the dialog's own Load… footer button.
/// The loaded colours and transparent entry are dropped from the params and the applied table:
/// the preset replaces them, and `transparent: null` clears the document's old index.
#[test]
fn a_preset_picked_after_load_replaces_the_loaded_colours_and_clears_transparency() {
    let files = Arc::new(ScriptedFiles::held());
    let app = transparent_bars_app(crate::Services { files: Some(files.clone()), ..Default::default() });
    let mut h = harness(app);
    let id = opened(&mut h);
    assert!(fields_of(h.state(), id).get("colors").is_none(), "the dialog opens with no loaded colours");

    h.get_by_label("Load…").click();
    h.run_steps(2);
    let act = photocraft_engine::swatch_cmds::act_bytes(&[[255, 0, 0], [0, 255, 0], [0, 0, 255]], Some(1)).expect("an .act file");
    files.answer(Picked::Contents(vec![("table.act".into(), act)])).expect("the Load… picker is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    let loaded = fields_of(h.state(), id);
    assert_eq!(loaded.text("table"), Some("custom"), "Load… selects Custom");
    assert_eq!(
        loaded.get("colors"),
        Some(&FieldValue::List(vec![FieldValue::Text("#ff0000".into()), FieldValue::Text("#00ff00".into()), FieldValue::Text("#0000ff".into()),])),
        "Load… fills the colours: {loaded:?}"
    );
    assert_eq!(loaded.int("transparent"), Some(1), "Load… fills the transparent entry");

    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "table", json!("blackBody")).expect("the Table menu takes a preset");
    h.run_steps(3);
    let params = params_of(h.state(), id);
    assert_eq!(params["table"], json!("blackBody"));
    assert!(params.get("colors").is_none(), "the loaded colours do not ride along: {params}");
    assert_eq!(params.get("transparent"), Some(&Value::Null), "the preset clears the document's transparent entry: {params}");

    h.get_by_label("OK").click();
    h.run_steps(4);
    let table = h.state().session.active().expect("a document").doc.color_table.clone().expect("a table");
    assert_eq!(table.colors.len(), 256, "the preset's 256 entries were applied");
    assert_eq!(table.transparent, None, "the document's old transparent entry is cleared");
}

/// #24019 review: a preset picked before Load… is replaced by the loaded table: Load… selects
/// Custom and keeps the loaded colours and transparent entry in the params and the applied table.
#[test]
fn a_table_loaded_after_a_preset_keeps_custom_and_the_loaded_values() {
    let files = Arc::new(ScriptedFiles::held());
    let app = bars_app_with(crate::Services { files: Some(files.clone()), ..Default::default() });
    let mut h = harness(app);
    let id = opened(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "table", json!("blackBody")).expect("the Table menu takes a preset");
    h.run_steps(3);
    assert_eq!(fields_of(h.state(), id).text("table"), Some("blackBody"));

    h.get_by_label("Load…").click();
    h.run_steps(2);
    let act = photocraft_engine::swatch_cmds::act_bytes(&[[255, 0, 0], [0, 255, 0], [0, 0, 255]], Some(1)).expect("an .act file");
    files.answer(Picked::Contents(vec![("table.act".into(), act)])).expect("the Load… picker is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    let loaded = fields_of(h.state(), id);
    assert_eq!(loaded.text("table"), Some("custom"), "Load… replaces the picked preset with Custom: {loaded:?}");
    assert_eq!(
        loaded.get("colors"),
        Some(&FieldValue::List(vec![FieldValue::Text("#ff0000".into()), FieldValue::Text("#00ff00".into()), FieldValue::Text("#0000ff".into()),])),
        "Load… fills the colours: {loaded:?}"
    );
    assert_eq!(loaded.int("transparent"), Some(1), "Load… fills the transparent entry");
    let params = params_of(h.state(), id);
    assert_eq!(params["table"], json!("custom"));
    assert_eq!(params["colors"], json!(["#ff0000", "#00ff00", "#0000ff"]), "the loaded colours reach the command: {params}");
    assert_eq!(params["transparent"], json!(1), "the loaded transparent entry reaches the command: {params}");

    h.get_by_label("OK").click();
    h.run_steps(4);
    let table = h.state().session.active().expect("a document").doc.color_table.clone().expect("a table");
    assert_eq!(table.colors, vec![[255, 0, 0], [0, 255, 0], [0, 0, 255]], "the loaded table replaced the preset");
    assert_eq!(table.transparent, Some(1), "the loaded transparent entry was applied");
}

/// #24019 review: Load… then Reset in the dialog restores the opening values, so neither the
/// loaded colours nor the transparent entry are sent.
#[test]
fn reset_after_load_drops_the_loaded_colours_and_transparency() {
    let files = Arc::new(ScriptedFiles::held());
    let app = bars_app_with(crate::Services { files: Some(files.clone()), ..Default::default() });
    let mut h = harness(app);
    let id = opened(&mut h);
    h.get_by_label("Load…").click();
    h.run_steps(2);
    let act = photocraft_engine::swatch_cmds::act_bytes(&[[0, 255, 255], [255, 0, 255]], Some(1)).expect("an .act file");
    files.answer(Picked::Contents(vec![("table.act".into(), act)])).expect("the Load… picker is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(fields_of(h.state(), id).get("colors").is_some(), "Load… filled the dialog");

    // Hold Alt so Cancel turns into Reset, then press the Reset button by its own label: the
    // button is narrower than Cancel and its centre differs across fonts (#24019 review).
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let reset = h.get_by_label("Reset").rect();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: reset.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(4);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some(), "Reset keeps the dialog open");
    let fields = fields_of(h.state(), id);
    assert!(fields.get("colors").is_none(), "Reset drops the loaded colours: {fields:?}");
    assert!(fields.get("transparent").is_none(), "Reset drops the loaded transparent entry: {fields:?}");
    let params = params_of(h.state(), id);
    assert!(params.get("colors").is_none() && params.get("transparent").is_none(), "Reset's params carry neither: {params}");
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

/// Load… as `color_table_ui::footer_action` fills the form after the picker: Table on Custom and the
/// document's colours inverted, with a transparent entry.
fn load_inverted(app: &mut PhotocraftApp, id: DialogId) {
    let table = app.session.active().expect("a document").doc.color_table.clone().expect("an indexed table");
    let loaded: Vec<String> = table.colors.iter().map(|[r, g, b]| format!("#{:02x}{:02x}{:02x}", 255 - r, 255 - g, 255 - b)).collect();
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    dialog.set_field("table", FieldValue::Text("custom".into()));
    dialog.set_field("colors", FieldValue::List(loaded.into_iter().map(FieldValue::Text).collect()));
    dialog.set_field("transparent", FieldValue::Int(0));
}

/// What the preview and OK send for the open dialog.
fn sent(app: &PhotocraftApp, id: DialogId) -> Value {
    crate::filter_dialog::command_params(COMMAND, app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields())
}

/// A preset picked after Load… is what the preview shows and OK applies: the loaded colours and
/// their transparent entry are not sent.
#[test]
fn a_preset_picked_after_load_is_what_the_preview_and_ok_apply() {
    let mut app = bars_app();
    let id = open(&mut app);
    load_inverted(&mut app, id);
    set_field(&mut app, id, "table", json!("blackBody"));
    let params = sent(&app, id);
    assert_eq!(params.get("table"), Some(&json!("blackBody")));
    assert_eq!(params.get("colors"), None, "the loaded colours are not sent with the preset: {params}");
    assert!(params.get("transparent").is_none_or(Value::is_null), "nor their transparent entry (absent or null): {params}");
    let shown = previewed(&mut app).expect("the preview shows the preset");
    for bar in bars(&shown) {
        assert!(bar.iter().all(|c| *c < 64), "the preview shows Black Body, not the loaded colours: {:?}", bars(&shown));
    }
    crate::dialogs::testing::confirm(&mut app, id).expect("OK runs the command");
    let doc = &app.session.active().expect("the document is open").doc;
    assert_eq!(pixels(doc), pixels(&shown), "OK applies what the preview showed");
    let preset = photocraft_engine::mode_cmds::preset_table("blackBody").expect("Black Body is a preset");
    let table = doc.color_table.as_ref().expect("an indexed table");
    assert_eq!(table.colors, preset, "the document takes the Black Body table");
    assert_eq!(table.transparent, None, "with no transparent entry");
}

/// Load… after a preset puts the Table menu on Custom, so the loaded colours are sent and shown.
#[test]
fn load_after_a_preset_applies_the_loaded_colours() {
    let mut app = bars_app();
    let id = open(&mut app);
    set_field(&mut app, id, "table", json!("spectrum"));
    load_inverted(&mut app, id);
    let params = sent(&app, id);
    assert_eq!(params.get("table"), Some(&json!("custom")));
    assert_eq!(params.get("colors").and_then(Value::as_array).map(Vec::len), Some(4), "the loaded colours are sent: {params}");
    assert_eq!(params.get("transparent"), Some(&json!(0)));
    let shown = previewed(&mut app).expect("the preview shows the loaded table");
    let shown = bars(&shown);
    // Entry 0 (the blue bar's) is the transparent one; every other bar takes its loaded (inverted) entry.
    assert_eq!([shown[0], shown[1], shown[3]], [[0, 255, 255], [255, 0, 255], [0, 0, 255]], "the loaded colours show: {shown:?}");
}

/// Reset after Load… restores the opening values: the loaded colours are not sent and the preview
/// shows the document's own table again.
#[test]
fn reset_after_load_drops_the_loaded_colours() {
    let mut app = bars_app();
    let id = open(&mut app);
    let opening = sent(&app, id);
    load_inverted(&mut app, id);
    let ctx = app.ctx().clone();
    assert!(app.framework.dialogs.reset_by_id(&ctx, id), "Reset changes the loaded form");
    let params = sent(&app, id);
    assert_eq!(params, opening, "Reset sends what the dialog opened with");
    assert_eq!(params.get("colors"), None, "no loaded colours after Reset: {params}");
    if let Some(shown) = previewed(&mut app) {
        assert_eq!(bars(&shown), vec![[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]], "the preview shows the opening table");
    }
}
