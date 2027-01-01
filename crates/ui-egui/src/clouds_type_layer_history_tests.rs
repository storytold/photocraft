//! #30237: Clouds and Difference Clouds on a type layer are one history step named after the filter, from the rasterize
//! prompt (either answer) and with `"rasterize": true`, so one undo brings the editable text back.

use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::jobs::Started;
use serde_json::json;

use super::filter_type_layer_history_tests::through_prompt;
use super::tests::{active_content, answer, app_with, choose, menu, past, prompt};
use super::*;

const FILTERS: [(&str, &str); 2] = [("filter.render.clouds", "Clouds"), ("filter.render.differenceClouds", "Difference Clouds")];

fn label(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.current_label().to_owned()
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn is_type(app: &PhotocraftApp, layer: LayerId) -> bool {
    matches!(app.session.active().unwrap().doc.layer(layer).unwrap().content, LayerContent::Text(_))
}

/// Rasterize in the prompt: one step named after the filter; undo gives the type layer back, redo the clouds.
#[test]
fn rasterize_in_the_prompt_is_one_step_named_after_the_filter() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (before, layer) = (past(&app), active(&app));
        through_prompt(&mut app, filter, "proceed");
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, name.to_owned(), "Pixel"), "{filter}");
        let clouds = app.session.active().unwrap().doc.layer(layer).unwrap().content.clone();
        app.run("edit.undo", json!({})).unwrap();
        assert!(is_type(&app, layer), "{filter}: one undo brings the editable text back");
        app.run("edit.redo", json!({})).unwrap();
        assert!(app.session.active().unwrap().doc.layer(layer).unwrap().content == clouds, "{filter}: redo brings the clouds back");
    }
}

/// Convert to Smart Object in the prompt: one step named after the filter, with that smart filter.
#[test]
fn convert_in_the_prompt_is_one_step_named_after_the_filter() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let (before, layer) = (past(&app), active(&app));
        through_prompt(&mut app, filter, "alternate");
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, name.to_owned(), "Smart Object"), "{filter}");
        let st = app.session.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("{filter}: a smart object") };
        assert_eq!(sm.smart_filters.iter().map(|f| f.command.as_str()).collect::<Vec<_>>(), [filter]);
        app.run("edit.undo", json!({})).unwrap();
        assert!(is_type(&app, layer), "{filter}: one undo brings the type layer back");
    }
}

/// `"rasterize": true` on a type layer is one step named after the filter, inline and as a job; two runs on two type
/// layers are two steps.
#[test]
fn rasterize_true_is_one_step_per_run() {
    for (filter, name) in FILTERS {
        let mut app = app_with(Kind::Type);
        let before = past(&app);
        app.session.execute(filter, json!({"rasterize": true})).unwrap();
        assert_eq!((past(&app), label(&app), active_content(&app)), (before + 1, name.to_owned(), "Pixel"), "{filter}");
        app.run("type.create", json!({"x": 10, "y": 70, "text": "World"})).unwrap();
        let (before, layer) = (past(&app), active(&app));
        let Started::Job(job) = app.session.start(filter, json!({"rasterize": true})).unwrap() else { panic!("{filter} runs as a job") };
        app.session.wait_job(job).unwrap();
        assert_eq!((past(&app), label(&app)), (before + 1, name.to_owned()), "{filter}: the second run is a step of its own");
        app.run("edit.undo", json!({})).unwrap();
        assert!(is_type(&app, layer), "{filter}: one undo brings the second type layer back");
        assert_eq!(app.session.active().unwrap().history.entries().iter().filter(|e| *e == name).count(), 1, "{filter}: the first run's step");
    }
}

/// Cancel in the prompt changes nothing; Difference Clouds in a Lab document is refused before anything is rasterized.
#[test]
fn cancel_and_refusals_change_nothing() {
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
    let mut app = app_with(Kind::Type);
    app.run("image.mode.lab", json!({})).unwrap();
    let (before, layer) = (past(&app), active(&app));
    assert!(app.session.execute("filter.render.differenceClouds", json!({"rasterize": true})).is_err());
    assert_eq!(past(&app), before);
    assert!(is_type(&app, layer));
}
