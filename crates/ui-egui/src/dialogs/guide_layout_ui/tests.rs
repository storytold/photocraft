use craft::ui::dialog::StackDialog;
use egui_kittest::Harness;

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width":1200,"height":800})).unwrap();
    PhotocraftApp::new(session, crate::Services::default())
}

/// A harness whose every pass runs the dialog host, as the shell does.
fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app)
}

fn open_dialog(h: &mut Harness<'static, Box<PhotocraftApp>>) -> DialogId {
    let id = open(h.state_mut()).unwrap();
    h.run_steps(2);
    id
}

fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    let ctx = h.ctx.clone();
    let result = h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value);
    h.run_steps(2);
    result
}

/// Sets the group field after `edit` changed what the dialog reports for it.
fn set_group(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId, field: &str, edit: impl FnOnce(&mut Value)) {
    let mut group = fields(h, id)[field].clone();
    edit(&mut group);
    set(h, id, field, group).unwrap();
}

fn confirm(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId) -> bool {
    let accepted = crate::dialogs::testing::confirm(h.state_mut(), id).is_ok();
    h.run_steps(3);
    accepted
}

fn cancel(h: &mut Harness<'static, Box<PhotocraftApp>>, id: DialogId) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);
}

fn fields(h: &Harness<'static, Box<PhotocraftApp>>, id: DialogId) -> Value {
    h.state().framework.dialogs.get_by_id::<HostedGuideLayoutDialog>(id).unwrap().json_fields().unwrap()
}

fn shown(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<(Guides, Color32)> {
    preview(h.state(), &h.state().session.active().unwrap().doc)
}

fn guides(h: &Harness<'static, Box<PhotocraftApp>>) -> Guides {
    h.state().session.active().unwrap().doc.guides.clone()
}

#[test]
fn applying_a_previewed_layout_reveals_hidden_guides() {
    for hidden in ["extras", "canvas", "guides"] {
        let mut app = app();
        match hidden {
            "extras" => app.ui.view.extras = false,
            "canvas" => app.ui.view.show.canvas_guides = false,
            _ => app.ui.extras.guides = false,
        }
        let mut h = harness(app);
        let id = open_dialog(&mut h);
        assert!(shown(&h).is_some(), "the dialog shows a preview despite hidden {hidden}");
        assert!(confirm(&mut h, id));
        assert!(!guides(&h).vertical.is_empty(), "the layout was actually created");
        assert!(shown(&h).is_none(), "the temporary preview is gone");
        let app = h.state();
        assert!(app.ui.view.shows(app.ui.view.show.canvas_guides) && app.ui.extras.guides, "applied guides must remain visible when {hidden} was hidden");
    }
}

#[test]
fn cancelling_invalid_and_empty_layouts_keep_guides_hidden() {
    for action in ["cancel", "invalid", "empty"] {
        let mut app = app();
        app.ui.view.extras = false;
        app.ui.view.show.canvas_guides = false;
        app.ui.extras.guides = false;
        let mut h = harness(app);
        let id = open_dialog(&mut h);
        match action {
            "cancel" => cancel(&mut h, id),
            "invalid" => {
                assert!(set(&mut h, id, "target", json!("selectedArtboards")).is_err(), "no artboard is selected");
                cancel(&mut h, id);
            }
            _ => {
                set_group(&mut h, id, "columns", |c| c["enabled"] = json!(false));
                set(&mut h, id, "marginEnabled", json!(false)).unwrap();
                assert!(!confirm(&mut h, id), "an empty layout is rejected");
                assert!(h.state().framework.dialogs.is_open::<HostedGuideLayoutDialog>());
            }
        }
        let g = guides(&h);
        assert!(g.vertical.is_empty() && g.horizontal.is_empty(), "{action}");
        let app = h.state();
        assert!(!app.ui.view.extras && !app.ui.view.show.canvas_guides && !app.ui.extras.guides, "{action} must not change visibility");
    }
}

#[test]
fn typing_previews_without_editing_and_cancel_restores_preferences_and_lines() {
    let mut app = app();
    app.run(COMMAND, json!({"margin":50})).unwrap();
    let original = app.session.active().unwrap().doc.guides.clone();
    let revision = app.session.active().unwrap().revision;
    let color = app.session.prefs().guides_grid_and_slices.guide_color.clone();
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| c["number"] = json!(5));
    set_group(&mut h, id, "rows", |r| {
        r["enabled"] = json!(true);
        r["number"] = json!(3);
    });
    set(&mut h, id, "color", json!({"r": 1.0, "g": 0.0, "b": 1.0, "a": 1.0})).unwrap();
    set(&mut h, id, "clearExisting", json!(true)).unwrap();
    let (pending, shown_color) = shown(&h).unwrap();
    assert_ne!(pending, original);
    assert_eq!(shown_color, Color32::from_rgb(255, 0, 255));
    assert_eq!(h.state().session.active().unwrap().revision, revision);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.guide_color, color);
    cancel(&mut h, id);
    assert!(shown(&h).is_none());
    assert_eq!(guides(&h), original);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.guide_color, color);
}

#[test]
fn ok_matches_preview_and_is_one_undo_step() {
    let mut app = app();
    app.run(COMMAND, json!({"columns":2})).unwrap();
    let original = app.session.active().unwrap().doc.guides.clone();
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| c["number"] = json!(3));
    set_group(&mut h, id, "rows", |r| {
        r["enabled"] = json!(true);
        r["number"] = json!(2);
    });
    set(&mut h, id, "centerColumns", json!(true)).unwrap();
    set(&mut h, id, "clearExisting", json!(true)).unwrap();
    set(&mut h, id, "color", json!({"r": 1.0, "g": 0.0, "b": 1.0, "a": 1.0})).unwrap();
    let expected = shown(&h).unwrap().0;
    assert!(confirm(&mut h, id));
    assert_eq!(guides(&h), expected);
    assert_eq!(h.state().session.prefs().guides_grid_and_slices.guide_color, "#ff00ff");
    assert!(shown(&h).is_none());
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(guides(&h), original);
}

#[test]
fn preview_off_and_foreign_document_never_replace_guides() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    set(&mut h, id, "preview", json!(false)).unwrap();
    assert!(shown(&h).is_none());
    set(&mut h, id, "preview", json!(true)).unwrap();
    assert!(shown(&h).is_some());
    h.state_mut().run("file.new", json!({"width":50,"height":50})).unwrap();
    assert!(shown(&h).is_none(), "the layout belongs to the document it opened on");
    confirm(&mut h, id);
    let g = guides(&h);
    assert!(g.vertical.is_empty() && g.horizontal.is_empty(), "the other document is untouched");
}

#[test]
fn invalid_fields_keep_last_valid_preview_and_dialog_open() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    let expected = shown(&h).unwrap().0;
    // Seven gutters of 1000 px cannot fit 1200 px.
    set_group(&mut h, id, "columns", |c| c["gutter"]["value"] = json!(1000));
    assert!(!confirm(&mut h, id));
    assert!(h.state().framework.dialogs.is_open::<HostedGuideLayoutDialog>());
    assert_eq!(shown(&h).unwrap().0, expected);
}

/// A unitless length is remembered as the length it applied, so a later ruler unit change does not reinterpret it.
#[test]
fn remembered_lengths_keep_their_size_when_the_ruler_unit_changes() {
    let mut app = app();
    app.ui.view.guide_layout = json!({"gutter": 5, "margin": [5, 5, 5, 5]});
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    assert!(confirm(&mut h, id));
    h.state_mut().session.prefs.edit(|p| p.units_and_rulers.rulers = Unit::Millimeters);
    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    let mm = 5.0 / 72.0 * 25.4;
    assert!((f["columns"]["gutter"]["value"].as_f64().unwrap() - mm).abs() < 1e-3, "{f}");
    assert!((f["margin"][0]["value"].as_f64().unwrap() - mm).abs() < 1e-3, "{f}");
}

/// Percent is of each selected artboard, not of the document: 50% of a 140 x 40 board is a 70 px column, centred in
/// it; the field reopens still in percent.
#[test]
fn percent_is_of_the_selected_artboard_and_stays_percent() {
    let mut app = app();
    app.run("layer.new.artboard", json!({"rect": [200, 100, 140, 40]})).unwrap();
    app.ui.view.guide_layout = json!({
        "target": "selectedArtboards", "columns": 1, "width": "50%", "centerColumns": true, "clearExisting": true,
        "rows": 0, "marginEnabled": false,
    });
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["target"], "selectedArtboards");
    assert!(confirm(&mut h, id));
    let g = guides(&h);
    assert!(g.vertical.contains(&235.0) && g.vertical.contains(&305.0), "{:?}", g.vertical);
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["columns"]["size"]["value"], 50.0);
}

/// A launch on the preferences kept in `files` (the settings store's file, in memory), with a document open: the
/// next start after a quit when `files` already holds what an earlier launch saved.
fn launch(files: &std::sync::Arc<craft::settings::testing::MemoryFiles>) -> Box<PhotocraftApp> {
    let options = craft::settings::OpenOptions::new(craft::settings::Location::Dir("/memory/photocraft-guide-layout".into())).files(files.clone());
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width":1200,"height":800})).unwrap();
    PhotocraftApp::new(session, crate::Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() })
}

/// `app` under the app's own frame (its hooks around each pass, as eframe runs them), so what the framework saves
/// reaches the preferences and the settings file as in the running app.
fn framed(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    use crate::app::framework::BuildApp;
    let mut h = Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_app(|ui: &mut egui::Ui, app: &mut PhotocraftApp| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h
}

/// A launch whose saved values hold `layout` as the remembered New Guide Layout, written through the settings store as
/// a hand-edited or damaged file would be read.
fn launch_with_saved(layout: Value) -> Harness<'static, Box<PhotocraftApp>> {
    let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
    let mut first = framed(launch(&files));
    let ctx = first.ctx.clone();
    set_saved_value(&ctx, &REMEMBERED, Some(layout));
    first.run_steps(2);
    crate::prefs_ui::save_preferences(first.state_mut()).unwrap();
    framed(launch(&files))
}

/// The layout the last OK saved, if any.
fn saved(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<Value> {
    saved_value::<Option<Value>>(h.state().ctx(), &REMEMBERED)
}

/// The dialog reopens with the layout the last OK applied, after a restart too (#12978).
#[test]
fn the_confirmed_layout_survives_a_restart() {
    let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
    let mut h = framed(launch(&files));
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| {
        c["number"] = json!(3);
        // The unit is explicit: a first-ever layout seeds the gutter from the
        // Units & Rulers preference in points, and the remembered layout stores
        // applied pixels, so an exact round trip needs the unit stated here.
        c["gutter"]["value"] = json!(12);
        c["gutter"]["unit"] = json!("pixels");
    });
    set_group(&mut h, id, "rows", |r| {
        r["enabled"] = json!(true);
        r["number"] = json!(2);
    });
    set(&mut h, id, "centerColumns", json!(true)).unwrap();
    set(&mut h, id, "clearExisting", json!(true)).unwrap();
    let before = fields(&h, id);
    assert!(confirm(&mut h, id));
    // Written to the settings file and read back by the next launch.
    crate::prefs_ui::save_preferences(h.state_mut()).unwrap();

    let mut h = framed(launch(&files));
    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    for key in ["columns", "rows", "margin", "centerColumns", "clearExisting", "target"] {
        assert_eq!(f[key], before[key], "{key}");
    }
    assert_eq!(f["columns"]["number"], 3);
    assert_eq!((&f["rows"]["enabled"], &f["rows"]["number"]), (&json!(true), &json!(2)));
}

/// Only OK remembers: Cancel and an OK that fails leave the saved layout as it was, and the colour is not part of it.
#[test]
fn cancel_and_a_failed_ok_keep_the_saved_layout() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| c["number"] = json!(3));
    cancel(&mut h, id);
    assert_eq!(saved(&h), None, "Cancel saves nothing");

    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| c["number"] = json!(4));
    assert!(confirm(&mut h, id));
    let kept = saved(&h).unwrap();
    assert_eq!(kept["columns"], 4);
    assert!(kept.get("color").is_none(), "only the layout is saved: {kept}");

    // Seven gutters of 1000 px cannot fit 1200 px: OK fails and the dialog stays open.
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| {
        c["number"] = json!(5);
        c["gutter"]["value"] = json!(1000);
    });
    assert!(!confirm(&mut h, id));
    cancel(&mut h, id);
    assert_eq!(saved(&h), Some(kept));
}

/// A hand-edited preferences file can't break the dialog: each bad value keeps its default, the good ones still load.
#[test]
fn a_corrupt_saved_layout_keeps_the_defaults() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    let factory = fields(&h, id);
    cancel(&mut h, id);

    let bad = json!({
        "columns": "many",
        "gutter": -3,
        "rowGutter": 6,
        "margin": [1, 2, 3],
        "centerColumns": 1,
        "clearExisting": true,
        "target": "moon",
        "bogus": true,
    });
    let mut h = launch_with_saved(bad);
    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    assert_eq!(f["columns"]["number"], factory["columns"]["number"]);
    // The gutter keeps its factory default, not the Units & Rulers preference the
    // first-ever layout seeds from: a saved layout exists, however corrupt (#23186).
    assert_eq!(f["columns"]["gutter"]["value"], 20.0, "{f}");
    assert_eq!((&f["margin"], &f["centerColumns"], &f["target"]), (&factory["margin"], &factory["centerColumns"], &factory["target"]));
    assert_eq!(f["clearExisting"], json!(true), "the good value loads");
    assert_eq!(f["rows"]["gutter"]["value"].as_f64(), Some(6.0), "the good value loads");
    assert!(confirm(&mut h, id), "the dialog still works");

    let mut h = launch_with_saved(json!("junk"));
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id), factory);
}

/// The target and the Columns, Rows and Margin checkboxes come back after a restart too: an OK on the selected artboards
/// with Columns and Margin off reopens that way when an artboard is selected again, and falls back to the document when
/// none is.
#[test]
fn the_confirmed_target_and_sections_survive_a_restart() {
    let board = json!({"rect": [200, 100, 140, 40]});
    let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
    let mut h = framed(launch(&files));
    h.state_mut().run("layer.new.artboard", board.clone()).unwrap();
    let id = open_dialog(&mut h);
    set(&mut h, id, "target", json!("selectedArtboards")).unwrap();
    set_group(&mut h, id, "columns", |c| c["enabled"] = json!(false));
    set_group(&mut h, id, "rows", |r| {
        r["enabled"] = json!(true);
        r["number"] = json!(2);
    });
    set(&mut h, id, "marginEnabled", json!(false)).unwrap();
    assert!(confirm(&mut h, id));
    crate::prefs_ui::save_preferences(h.state_mut()).unwrap();

    let mut h = framed(launch(&files));
    h.state_mut().run("layer.new.artboard", board).unwrap();
    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    assert_eq!(f["target"], "selectedArtboards");
    assert_eq!((&f["columns"]["enabled"], &f["rows"]["enabled"], &f["rows"]["number"]), (&json!(false), &json!(true), &json!(2)));
    assert_eq!(f["marginEnabled"], json!(false));
    cancel(&mut h, id);

    let mut h = framed(launch(&files));
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["target"], "document", "no artboard selected");
}

/// Preferences ▸ Units & Rulers ▸ Gutter: the first layout starts from the preferred gutter;
/// once the dialog has been used, its remembered values win.
#[test]
fn the_first_layout_starts_from_the_units_and_rulers_gutter() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 12.0, "the preference's default, in points, shown in the ruler unit");
    assert!(!h.state().ui.view.guide_layout_saved, "nothing confirmed yet");
    assert!(confirm(&mut h, id));
    assert!(h.state().ui.view.guide_layout_saved, "confirming marks the layout saved");
    // The dialog has been used: its remembered values win, not the new preference.
    h.state_mut().session.prefs.edit(|p| p.units_and_rulers.gutter = 8.0);
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 12.0, "remembered values stay");
}

/// A layout saved with exactly the factory defaults still counts as remembered: a
/// later Units & Rulers gutter change must not reseed its gutter (#3549 review).
#[test]
fn a_saved_default_layout_is_not_reseeded_from_the_gutter_preference() {
    let mut app = app();
    app.ui.view.guide_layout = crate::view_cmds::default_guide_layout();
    app.ui.view.guide_layout_saved = true;
    app.session.prefs.edit(|p| p.units_and_rulers.gutter = 8.0);
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 20.0, "the remembered default gutter wins over the changed preference");
}

/// The same after a restart: a layout an earlier session saved counts as remembered
/// even when it equals the factory defaults, so the gutter preference does not
/// reseed it (#23186, on the persisted layout from #12978).
#[test]
fn a_layout_saved_by_an_earlier_session_is_not_reseeded_from_the_gutter_preference() {
    let mut h = launch_with_saved(crate::view_cmds::default_guide_layout());
    h.state_mut().session.prefs.edit(|p| p.units_and_rulers.gutter = 8.0);
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 20.0, "the saved default gutter wins over the changed preference");
}

/// A first layout with no remembered values still starts from the gutter preference,
/// not the factory default: only a confirmed layout counts as remembered.
#[test]
fn an_unsaved_default_layout_still_starts_from_the_gutter_preference() {
    let mut app = app();
    app.session.prefs.edit(|p| p.units_and_rulers.gutter = 8.0);
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 8.0, "first use seeds from the preference");
}

/// A typed gutter converts at the document's resolution: the "12 pt" seeded from the
/// preference is 50 px at 300 dpi and 12 px at 72 dpi (option B, #3549 review). The
/// dialog's fields keep the stored points value; the guides carry the conversion.
#[test]
fn a_typed_gutter_converts_at_the_documents_resolution() {
    for (resolution, gap) in [(300.0, 50.0), (72.0, 12.0)] {
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 1200, "height": 800, "resolution": resolution})).unwrap();
        let app = PhotocraftApp::new(session, crate::Services::default());
        let mut h = harness(app);
        let id = open_dialog(&mut h);
        assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 12.0, "seeded from the preference, in points");
        assert_eq!(fields(&h, id)["columns"]["gutter"]["unit"], "points");
        set_group(&mut h, id, "columns", |c| c["number"] = json!(2));
        assert!(confirm(&mut h, id));
        // Two columns across 1200 px with the gutter between them.
        let col = (1200.0 - gap) / 2.0;
        assert_eq!(guides(&h).vertical, vec![0.0, col, col + gap, 1200.0], "at {resolution} dpi");
    }
}

/// A typed gutter is read in its own unit and converted at the document's resolution.
#[test]
fn typed_gutters_convert_to_pixels_on_confirm() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| {
        c["number"] = json!(2);
        c["gutter"]["value"] = json!(12.0);
        c["gutter"]["unit"] = json!("points");
    });
    set_group(&mut h, id, "rows", |r| {
        r["enabled"] = json!(true);
        r["number"] = json!(2);
        r["gutter"]["value"] = json!(2.0);
        r["gutter"]["unit"] = json!("centimetres");
    });
    assert!(confirm(&mut h, id));
    assert_eq!(guides(&h).vertical, vec![0.0, 594.0, 606.0, 1200.0], "12 pt is 12 px at 72 dpi");
    let remembered = &h.state().ui.view.guide_layout;
    assert!((remembered["rowGutter"].as_f64().unwrap() - 2.0 / 2.54 * 72.0).abs() < 1e-6, "2 cm remembered as pixels: {remembered}");
}

/// An unparseable gutter is rejected on confirm, not silently treated as zero.
#[test]
fn an_unparseable_gutter_keeps_the_dialog_open() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    let expected = shown(&h).unwrap().0;
    let mut group = fields(&h, id)["columns"].clone();
    group["number"] = json!(2);
    group["gutter"]["value"] = json!("banana");
    assert!(set(&mut h, id, "columns", group).is_err(), "an unparseable gutter is rejected");
    assert!(h.state().framework.dialogs.is_open::<HostedGuideLayoutDialog>(), "the dialog stays open");
    assert_eq!(shown(&h).unwrap().0, expected, "the last valid preview is kept");
    // A valid typed value confirms fine from the same state.
    set_group(&mut h, id, "columns", |c| {
        c["gutter"]["value"] = json!(12.0);
        c["gutter"]["unit"] = json!("points");
    });
    assert!(confirm(&mut h, id));
}

/// First use with non-pixel rulers still starts from the gutter preference: the
/// factory layout read through inch rulers must not defeat the first-use check
/// just because its lengths are no longer in pixels (#23186 review).
#[test]
fn the_first_layout_seeds_the_gutter_with_non_pixel_rulers() {
    let mut app = app();
    app.session.prefs.edit(|p| p.units_and_rulers.rulers = Unit::Inches);
    let mut h = harness(app);
    let id = open_dialog(&mut h);
    // The seeded preference as a points length, not the 20 px factory gutter
    // the inch rulers would otherwise have left in place.
    assert_eq!(fields(&h, id)["columns"]["gutter"]["value"], 12.0, "seeded from the preference");
    assert_eq!(fields(&h, id)["columns"]["gutter"]["unit"], "points");
}

/// The canvas is memoized: the preview's guides move with the dialog's values, with no input reaching the canvas.
#[test]
fn changing_the_columns_changes_the_canvas_version() {
    let mut h = harness(app());
    let id = open_dialog(&mut h);
    set_group(&mut h, id, "columns", |c| c["number"] = json!(3));
    let first = crate::panels::region_versions::canvas(h.state());
    set_group(&mut h, id, "columns", |c| c["number"] = json!(5));
    assert_ne!(crate::panels::region_versions::canvas(h.state()), first);
}
