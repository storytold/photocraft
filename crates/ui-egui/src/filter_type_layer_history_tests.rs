//! #30052: Average, Blur and Blur More on a type layer are one history step named after the filter, from the rasterize
//! prompt (either answer) and with `"rasterize": true`, so one undo brings the editable text back. Filters with a
//! dialog, Last Filter and other layer kinds keep their steps.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::jobs::Started;
use serde_json::{Value, json};

use super::tests::{BLUR, active_content, answer, app_with, choose, filter_dialog, menu, past, prompt};
use super::*;

/// The three filters and the names of their history steps.
const FILTERS: [(&str, &str); 3] = [("filter.blur.average", "Average"), ("filter.blur.blur", "Blur"), ("filter.blur.blurMore", "Blur More")];

fn label(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.current_label().to_owned()
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn content(app: &PhotocraftApp, layer: LayerId) -> LayerContent {
    app.session.active().unwrap().doc.layer(layer).unwrap().content.clone()
}

fn undo(app: &mut PhotocraftApp) {
    app.run("edit.undo", json!({})).unwrap();
}

fn redo(app: &mut PhotocraftApp) {
    app.run("edit.redo", json!({})).unwrap();
}

/// Chooses `filter` from the menu on the active type layer and answers the prompt with `choice`.
pub(super) fn through_prompt(app: &mut PhotocraftApp, filter: &str, choice: &str) {
    menu(app, filter).unwrap();
    let id = prompt(app).unwrap_or_else(|| panic!("{filter}: the prompt opens"));
    choose(app, id, choice).unwrap();
    answer(app, id);
    assert!(prompt(app).is_none(), "{filter}: the prompt closed");
    assert!(!app.ui.status_error, "{filter}: {}", app.ui.status);
}

/// Rasterize in the prompt: one step named after the filter; one undo gives the editable type layer back, redo the
/// filtered pixels.
#[test]
fn rasterize_in_the_prompt_is_one_step_named_after_the_filter() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (before, layer) = (past(&app), active(&app));
        let text = content(&app, layer);
        through_prompt(&mut app, filter, "proceed");
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, name.to_owned(), "Pixel"), "{filter}");
        let filtered = content(&app, layer);
        undo(&mut app);
        assert_eq!(past(&app), before, "{filter}");
        assert!(content(&app, layer) == text, "{filter}: one undo brings the editable text back");
        redo(&mut app);
        assert!(content(&app, layer) == filtered, "{filter}: redo brings the filtered pixels back");
        assert_eq!(label(&app), name, "{filter}");
    }
}

/// Convert to Smart Object in the prompt: one step named after the filter, the layer a smart object with that smart
/// filter; one undo gives the type layer back.
#[test]
fn convert_in_the_prompt_is_one_step_named_after_the_filter() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (before, layer) = (past(&app), active(&app));
        through_prompt(&mut app, filter, "alternate");
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, name.to_owned(), "Smart Object"), "{filter}");
        let LayerContent::Smart(sm) = content(&app, active(&app)) else { panic!("{filter}: a smart object") };
        assert_eq!(sm.smart_filters.iter().map(|f| f.command.as_str()).collect::<Vec<_>>(), [filter]);
        undo(&mut app);
        assert_eq!(past(&app), before, "{filter}");
        assert!(matches!(content(&app, layer), LayerContent::Text(_)), "{filter}: one undo brings the type layer back");
    }
}

/// `"rasterize": true` on a type layer is one step named after the filter, inline and as a background job.
#[test]
fn rasterize_true_is_one_step_named_after_the_filter() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (before, layer) = (past(&app), active(&app));
        app.session.execute(filter, json!({"rasterize": true})).unwrap();
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, name.to_owned(), "Pixel"), "{filter}");
        undo(&mut app);
        assert!(matches!(content(&app, layer), LayerContent::Text(_)), "{filter}: one undo brings the type layer back");

        let mut app = app_with(Kind::Type);
        let before = past(&app);
        let Started::Job(job) = app.session.start(filter, json!({"rasterize": true})).unwrap() else { panic!("{filter} runs as a job") };
        app.session.wait_job(job).unwrap();
        assert_eq!((past(&app), label(&app)), (before + 1, name.to_owned()), "{filter}: as a job");
        undo(&mut app);
        assert!(matches!(content(&app, active(&app)), LayerContent::Text(_)), "{filter}: as a job, one undo brings the type layer back");
    }
}

/// With background jobs on, as in the app, both answers are still one step: the filter's job joins the step when it
/// lands.
#[test]
fn the_prompt_is_one_step_when_the_filter_runs_as_a_job() {
    for choice in ["proceed", "alternate"] {
        let mut app = app_with(Kind::Type);
        let ctx = app.ctx().clone();
        app.background_jobs = true;
        let (before, layer) = (past(&app), active(&app));
        through_prompt(&mut app, "filter.blur.blurMore", choice);
        let started = std::time::Instant::now();
        while app.session.has_jobs() {
            crate::jobs_ui::tick(&mut app, &ctx);
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "Blur More did not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((past(&app), label(&app)), (before + 1, "Blur More".to_owned()), "{choice}");
        undo(&mut app);
        assert!(matches!(content(&app, layer), LayerContent::Text(_)), "{choice}: one undo brings the type layer back");
    }
}

/// Last Filter right after either answer is a step of its own: undoing it keeps the first run, and the journal holds no
/// history key for it to repeat.
#[test]
fn last_filter_after_the_prompt_is_a_step_of_its_own() {
    for choice in ["proceed", "alternate"] {
        let mut app = app_with(Kind::Type);
        let from = app.session.journal.len();
        through_prompt(&mut app, "filter.blur.blurMore", choice);
        assert!(app.session.journal[from..].iter().all(|(_, p)| p.get("coalesce").is_none()), "{choice}: {:?}", &app.session.journal[from..]);
        let (before, first) = (past(&app), app.session.active().unwrap().doc.clone());
        app.run("filter.lastFilter", json!({})).unwrap();
        assert_eq!((past(&app), label(&app)), (before + 1, "Blur More".to_owned()), "{choice}");
        undo(&mut app);
        assert!(*app.session.active().unwrap().doc == *first, "{choice}: undo keeps the first run");
    }
}

/// Two runs in a row on two type layers are two steps, by either way in.
#[test]
fn two_runs_on_two_type_layers_are_two_steps() {
    for way in ["proceed", "alternate", "rasterize"] {
        let mut app = app_with(Kind::Type);
        let run = |app: &mut PhotocraftApp| match way {
            "rasterize" => app.session.execute("filter.blur.average", json!({"rasterize": true})).map(|_| ()).unwrap(),
            choice => through_prompt(app, "filter.blur.average", choice),
        };
        run(&mut app);
        app.run("type.create", json!({"x": 10, "y": 70, "text": "World"})).unwrap();
        let before = past(&app);
        run(&mut app);
        assert_eq!((past(&app), label(&app)), (before + 1, "Average".to_owned()), "{way}");
        undo(&mut app);
        assert_eq!(active_content(&app), "Type", "{way}: the second layer is type again");
        let entries = app.session.active().unwrap().history.entries();
        assert_eq!(entries.iter().filter(|e| *e == "Average").count(), 1, "{way}: the first run keeps its own step");
    }
}

/// Cancel in the prompt changes nothing.
#[test]
fn cancel_in_the_prompt_changes_nothing() {
    for (filter, _) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (before, doc) = (past(&app), app.session.active().unwrap().doc.clone());
        menu(&mut app, filter).unwrap();
        let id = prompt(&app).unwrap();
        choose(&mut app, id, "cancel").unwrap();
        answer(&mut app, id);
        assert_eq!(past(&app), before, "{filter}");
        assert!(*app.session.active().unwrap().doc == *doc, "{filter}");
    }
}

/// A job cancelled after the rasterizing never leaves a step named after the filter; the layer stays rasterized, as
/// before #30052.
#[test]
fn a_cancelled_job_leaves_no_step_named_after_the_filter() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let before = past(&app);
        let Started::Job(job) = app.session.start(filter, json!({"rasterize": true})).unwrap() else { panic!("{filter} runs as a job") };
        assert!(app.session.cancel_job(job));
        assert_ne!(label(&app), name, "{filter}");
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, "Rasterize Type".to_owned(), "Pixel"), "{filter}");
    }
}

/// The journal still holds both commands, and running them again on the same document gives the same pixels.
#[test]
fn the_journal_holds_both_commands_and_replays_to_the_same_picture() {
    for (filter, _) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (from, layer) = (app.session.journal.len(), active(&app));
        through_prompt(&mut app, filter, "proceed");
        let entries: Vec<(String, Value)> = app.session.journal[from..].to_vec();
        assert_eq!(entries.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["layer.rasterize.type", filter]);
        let mut replay = app_with(Kind::Type);
        for (id, params) in entries {
            replay.session.execute(&id, params).unwrap();
        }
        assert!(content(&replay, active(&replay)) == content(&app, layer), "{filter}: the same picture");
    }
}

/// Unchanged: a filter with a dialog after the prompt, another filter without one, Last Filter and a shape layer keep
/// their steps.
#[test]
fn other_filters_last_filter_and_other_layers_keep_their_steps() {
    // Gaussian Blur opens its dialog on the rasterized layer: two steps.
    let mut app = app_with(Kind::Type);
    let before = past(&app);
    menu(&mut app, BLUR).unwrap();
    let id = prompt(&app).unwrap();
    answer(&mut app, id);
    let dialog = filter_dialog(&app, BLUR).expect("Gaussian Blur opens");
    answer(&mut app, dialog);
    assert_eq!(past(&app), before + 2);
    // Sharpen, not measured, keeps its two steps.
    let mut app = app_with(Kind::Type);
    let before = past(&app);
    through_prompt(&mut app, "filter.sharpen.sharpen", "proceed");
    assert_eq!((past(&app), label(&app)), (before + 2, "Sharpen".to_owned()));
    app.session.execute("type.create", json!({"x": 10, "y": 70, "text": "World"})).unwrap();
    let before = past(&app);
    app.session.execute("filter.sharpen.sharpen", json!({"rasterize": true})).unwrap();
    assert_eq!(past(&app), before + 2);
    // Last Filter repeating Average on a type layer is one step, as before.
    app.session.execute("filter.blur.average", json!({})).unwrap();
    app.session.execute("type.create", json!({"x": 10, "y": 20, "text": "Again"})).unwrap();
    let before_last = past(&app);
    app.session.execute("filter.lastFilter", json!({"rasterize": true})).unwrap();
    assert_eq!((past(&app), label(&app)), (before_last + 1, "Average".to_owned()));
    // A shape layer is rasterized as a step of its own.
    let mut app = app_with(Kind::Shape);
    let before = past(&app);
    app.session.execute("filter.blur.average", json!({"rasterize": true})).unwrap();
    assert_eq!((past(&app), label(&app)), (before + 2, "Average".to_owned()));
}

/// Another type layer selected while the prompt for the first one is open: neither answer rasterizes, converts or
/// filters the newly selected layer (or the first one), and the status says why.
#[test]
fn an_answer_after_another_layer_was_selected_changes_nothing() {
    for (filter, _) in FILTERS {
        for choice in ["proceed", "alternate"] {
            let mut app = app_with(Kind::Type);
            let first = active(&app);
            menu(&mut app, filter).unwrap();
            let id = prompt(&app).unwrap_or_else(|| panic!("{filter}: the prompt opens"));
            app.run("type.create", json!({"x": 10, "y": 70, "text": "Other"})).unwrap();
            let other = active(&app);
            assert_ne!(other, first);
            let before = past(&app);
            choose(&mut app, id, choice).unwrap();
            answer(&mut app, id);
            assert!(app.ui.status_error, "{filter} {choice}: the answer is refused");
            assert_eq!(past(&app), before, "{filter} {choice}: no history step");
            for layer in [first, other] {
                assert!(matches!(content(&app, layer), LayerContent::Text(_)), "{filter} {choice}: {layer:?} is still a type layer");
            }
        }
    }
}
