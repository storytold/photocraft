use photocraft_engine::actions_cmds::ActionsExt as _;
use serde_json::json;

use super::*;

fn app(dpi: f64, depth: u64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 20, "mode": "grayscale", "depth": depth, "resolution": dpi})).unwrap();
    app
}

fn open(app: &mut PhotocraftApp) -> craft::ui::dialog::DialogId {
    let id = crate::filter_dialog::open(app, COMMAND).expect("the Bitmap dialog opens");
    // The dialog is drawn once before its fields are set and answered, as the app's frame draws it.
    crate::canvas::testing::frame(app);
    id
}

/// OK, then the frames that take its answer and run the command.
fn confirm(app: &mut PhotocraftApp, id: craft::ui::dialog::DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
}

#[test]
fn ok_resamples_to_the_output_resolution() {
    let depth = 8;
    let mut app = app(72.0, depth);
    let ctx = app.ctx().clone();
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "method", json!("threshold")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "resolution", json!(144)).unwrap();
    confirm(&mut app, id);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height, doc.resolution_dpi, doc.mode), (80, 40, 144.0, photocraft_color::ColorMode::Bitmap), "{depth}");
}

#[test]
fn ok_with_custom_pattern_and_halftone_screen_converts() {
    for method in ["customPattern", "halftone"] {
        let mut app = app(72.0, 8);
        let ctx = app.ctx().clone();
        let id = open(&mut app);
        let set = |app: &mut PhotocraftApp, field: &str, value| app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
        set(&mut app, "method", json!(method));
        if method == "customPattern" {
            let pattern = photocraft_engine::pattern_cmds::resolve(&app.session, "").expect("a pattern").id.to_string();
            set(&mut app, "pattern", json!(pattern));
        }
        confirm(&mut app, id);
        if method == "halftone" {
            // Halftone Screen… asks for its settings in a second dialog, whose OK converts (#28996).
            let second = app.framework.dialogs.stack().top().expect("the Halftone Screen dialog");
            for (field, value) in [("frequency", json!(60)), ("angle", json!(30)), ("shape", json!("line"))] {
                app.framework.dialogs.set_json_field(&ctx, second, field, value).unwrap();
            }
            confirm(&mut app, second);
        }
        let doc = &app.session.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.mode), (40, photocraft_color::ColorMode::Bitmap), "{method}");
    }
}

#[test]
fn the_preview_keeps_the_canvas_size() {
    let app = app(72.0, 8);
    let st = app.session.active().unwrap();
    let p = json!({"method": "threshold", "resolution": 144});
    let shown = crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &p, 1).unwrap();
    assert_eq!((shown.size.width, shown.size.height), (40, 20));
    assert_eq!(shown.mode, photocraft_color::ColorMode::Bitmap);
}

#[test]
fn diffusion_preview_and_confirmation_share_the_dialog_seed() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    let mut app = app(72.0, 8);
    app.run("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    let id = open(&mut app);
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    let params = crate::filter_dialog::command_params(COMMAND, dialog.fields());
    let st = app.session.active().unwrap();
    let shown = crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &params, 1).unwrap();
    confirm(&mut app, id);
    let applied = &app.session.active().unwrap().doc;
    assert_eq!(shown.layers[0].surface().unwrap().read_region(shown.bounds()), applied.layers[0].surface().unwrap().read_region(applied.bounds()));
}

/// The dialog's seed is for its own preview and OK: a step recorded or recorded again from it draws new grain on each
/// replay (#31666).
#[test]
fn a_step_from_the_dialog_draws_new_grain_on_each_replay() {
    let pixels = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        doc.layers[0].surface().unwrap().read_region(doc.bounds())
    };
    let replays_differ = |app: &mut PhotocraftApp| {
        let runs = [(); 2].map(|()| {
            app.run("edit.undo", json!({})).unwrap();
            app.run("actions.play", json!({"action": "Dither"})).unwrap();
            pixels(app)
        });
        runs[0] != runs[1]
    };
    let mut app = app(72.0, 8);
    app.run("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    app.run("actions.record", json!({"name": "Dither"})).unwrap();
    let id = open(&mut app);
    confirm(&mut app, id);
    app.run("actions.stop", json!({})).unwrap();
    assert!(replays_differ(&mut app), "recorded from the dialog");

    app.run("edit.undo", json!({})).unwrap();
    let at = app.session.actions().list.actions().iter().position(|a| a.name == "Dither").unwrap();
    let dialog = crate::actions::record_again::open(&mut app, at, 0).unwrap()["dialog"].clone();
    let id = app.framework.dialogs.stack().top().unwrap();
    assert_eq!(dialog, json!(id.value()));
    crate::canvas::testing::frame(&mut app);
    confirm(&mut app, id);
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_color::ColorMode::Bitmap, "Record Again converts");
    assert!(replays_differ(&mut app), "recorded again from the dialog");
}

/// A step recorded from a call with its own `seed` keeps it, also when Record Again confirms it unchanged, and the
/// editor previews that grain.
#[test]
fn a_step_with_its_own_seed_repeats_its_grain_after_record_again() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    let pixels = |doc: &photocraft_doc::Document| doc.layers[0].surface().unwrap().read_region(doc.bounds());
    let shown = |app: &PhotocraftApp| pixels(&app.session.active().unwrap().doc);
    let seed = |app: &PhotocraftApp| {
        let list = &app.session.actions().list;
        list.actions().iter().find(|a| a.name == "Dither").unwrap().steps[0].params["seed"].as_f64()
    };
    let mut app = app(72.0, 8);
    app.run("edit.fill", json!({"contents": "color", "color": "#808080"})).unwrap();
    app.run("actions.record", json!({"name": "Dither"})).unwrap();
    app.run(COMMAND, json!({"method": "diffusion", "seed": 37})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    let grain = shown(&app);
    assert_eq!(seed(&app), Some(37.0));

    app.run("edit.undo", json!({})).unwrap();
    let at = app.session.actions().list.actions().iter().position(|a| a.name == "Dither").unwrap();
    crate::actions::record_again::open(&mut app, at, 0).unwrap();
    let id = app.framework.dialogs.stack().top().unwrap();
    crate::canvas::testing::frame(&mut app);
    let params = crate::filter_dialog::command_params(COMMAND, app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields());
    let st = app.session.active().unwrap();
    let preview = crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &params, 1).unwrap();
    assert!(pixels(&preview) == grain, "the preview shows the step's grain");
    confirm(&mut app, id);
    assert!(shown(&app) == grain, "OK applies the step's grain");
    assert_eq!(seed(&app), Some(37.0));

    app.run("edit.undo", json!({})).unwrap();
    app.run("actions.play", json!({"action": "Dither"})).unwrap();
    assert!(shown(&app) == grain, "a replay repeats the step's grain");
}
