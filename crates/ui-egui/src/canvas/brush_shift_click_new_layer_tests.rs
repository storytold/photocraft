//! #32202: the first Shift+click with the Brush on a layer added after the last stroke paints one dab, not a line from
//! the point painted on the old layer.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const FIRST: [f64; 2] = [20.5, 20.5];
const SECOND: [f64; 2] = [100.5, 20.5];
const THIRD: [f64; 2] = [100.5, 100.5];

/// Whether the active layer is painted halfway between `from` and `to`.
fn line(app: &PhotocraftApp, from: [f64; 2], to: [f64; 2]) -> bool {
    let [x, y] = [0, 1].map(|i| ((from[i] + to[i]) / 2.0) as i32);
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3] > 0.5
}

#[test]
fn a_new_layer_starts_afresh_and_an_existing_one_goes_on() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 120, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let existing = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Brush);
    testing::shown(&mut app);

    testing::click(&mut app, FIRST, Modifiers::NONE);
    app.run("layer.select", json!({"layer": existing.0})).unwrap();
    app.run("select.all", json!({})).unwrap();
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    assert!(line(&app, FIRST, SECOND), "a layer that was already there and another command keep the start point");

    app.run("layer.new.layer", json!({})).unwrap();
    testing::click(&mut app, THIRD, Modifiers::SHIFT);
    assert!(line(&app, THIRD, THIRD), "the dab at the click");
    assert!(!line(&app, SECOND, THIRD), "no line from the old layer");
    testing::click(&mut app, FIRST, Modifiers::SHIFT);
    assert!(line(&app, THIRD, FIRST), "the next line starts at that dab");
}

#[test]
fn a_press_that_adds_its_own_layer_judges_the_layer_it_was_on() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 120, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Hi", "size": 12})).unwrap();
    let old_type = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": pixels.0})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Brush);
    testing::shown(&mut app);
    testing::click(&mut app, FIRST, Modifiers::NONE);
    app.run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": true}})).unwrap();
    let preview = |app: &PhotocraftApp| crate::stroke_constraint::line_preview_start(app, Tool::Brush, true);

    app.run("layer.select", json!({"layer": old_type.0})).unwrap();
    assert!(preview(&app).is_some(), "a type layer that was already there keeps the start point");
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    assert!(line(&app, FIRST, SECOND), "so does the press on it, though it paints a layer it has just added");

    app.run("type.create", json!({"x": 10, "y": 90, "text": "Yo", "size": 12})).unwrap();
    assert!(preview(&app).is_none(), "no preview on a type layer added after the stroke");
    testing::click(&mut app, THIRD, Modifiers::SHIFT);
    assert!(line(&app, THIRD, THIRD), "the dab at the click");
    assert!(!line(&app, SECOND, THIRD), "and no line on the press either");
}

#[test]
fn the_background_turned_into_a_layer_keeps_the_start_point() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 120, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Brush);
    testing::shown(&mut app);
    testing::click(&mut app, FIRST, Modifiers::NONE);
    let preview = |app: &PhotocraftApp| crate::stroke_constraint::line_preview_start(app, Tool::Brush, true);

    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    let unlocked = app.session.active().unwrap().active_layer.unwrap();
    assert_ne!(unlocked, background);
    assert!(preview(&app).is_some(), "the same layer under a new id keeps the start point");

    // Another layer takes the old Background id: the unlocked one is still a layer that was there.
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.background().unwrap().id, background);
    app.run("layer.select", json!({"layer": unlocked.0})).unwrap();
    testing::click(&mut app, SECOND, Modifiers::SHIFT);
    // The unlocked Background is opaque white, so the black line shows in its colour, not its alpha.
    let st = app.session.active().unwrap();
    assert!(st.doc.layer(unlocked).unwrap().surface().unwrap().rgba(60, 20)[0] < 0.5, "the line goes on");
}

#[test]
fn an_earlier_converted_background_keeps_the_start_point_after_a_later_conversion() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 120, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let other = app.session.active().unwrap().active_layer.unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Brush);
    testing::shown(&mut app);
    testing::click(&mut app, FIRST, Modifiers::NONE);
    let preview = |app: &PhotocraftApp| crate::stroke_constraint::line_preview_start(app, Tool::Brush, true);

    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    let first = app.session.active().unwrap().active_layer.unwrap();
    // The old Background id goes to a new Background, which a second conversion turns into another layer.
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    let second = app.session.active().unwrap().active_layer.unwrap();
    assert_ne!(first, second);

    app.run("layer.select", json!({"layer": second.0})).unwrap();
    assert!(preview(&app).is_some(), "the latest converted layer keeps the start point");
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    assert!(preview(&app).is_some(), "the first converted layer keeps the start point after the second conversion");

    // Another layer takes the old Background id and keeps it as a normal layer, so the first converted layer becomes the
    // Background under its own new id. Converting it again still leads back to the id it was painted under.
    app.run("layer.select", json!({"layer": second.0})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    app.run("layer.setProps", json!({"layer": background.0, "opacity": 0.5})).unwrap();
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.background().unwrap().id, first);
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    assert!(preview(&app).is_some(), "a layer converted twice keeps the start point");

    // The same layer takes the free id back as the Background: it is still the layer that was there.
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.background().unwrap().id, first);
    assert!(preview(&app).is_some(), "the same layer under its earlier id keeps the start point");
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    assert!(preview(&app).is_some(), "and after one more conversion");

    // The id the converted layer had as the Background is free now. A layer added after the stroke takes it as its
    // Background, and what was recorded under that id for the old layer does not follow it.
    let converted = app.session.active().unwrap().active_layer.unwrap();
    assert!(app.session.active().unwrap().doc.layer(first).is_none(), "the id of the old Background is free");
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.background().unwrap().id, first, "the new Background reuses the id");
    assert!(preview(&app).is_none(), "a Background added after the stroke starts afresh, whatever the id held before");
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    assert!(preview(&app).is_none(), "and so does the layer it becomes");
    app.run("layer.select", json!({"layer": converted.0})).unwrap();
    assert!(preview(&app).is_some(), "the layer converted earlier still keeps the start point");
    // Undo brings back the old layer under the reused id, and Redo the new one.
    for _ in 0..4 {
        app.run("edit.undo", json!({})).unwrap();
    }
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    assert!(preview(&app).is_some(), "undo brings the old layer's age back with it");
    for _ in 0..3 {
        app.run("edit.redo", json!({})).unwrap();
    }
    app.run("layer.select", json!({"layer": first.0})).unwrap();
    assert!(preview(&app).is_none(), "and redo the new layer's");
}

#[test]
fn background_from_layer_keeps_the_age_of_the_layer_it_takes() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 120, "height": 120, "background": "transparent"})).unwrap();
    assert!(app.session.active().unwrap().doc.background().is_none());
    let old = app.session.active().unwrap().active_layer.unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 8, "hardness": 1.0}})).unwrap();
    app.session.tools.brush.smoothing.amount = 0.0;
    crate::tool_memory::select(&mut app, Tool::Brush);
    testing::shown(&mut app);
    testing::click(&mut app, FIRST, Modifiers::NONE);
    let preview = |app: &PhotocraftApp| crate::stroke_constraint::line_preview_start(app, Tool::Brush, true);

    // A layer added after the stroke leaves its id free by way of the Background, and the old layer takes it.
    app.run("layer.new.layer", json!({})).unwrap();
    let added = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("layer.select", json!({"layer": old.0})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.background().unwrap().id, added);
    assert!(preview(&app).is_some(), "an old layer under a newer id keeps the start point");

    // And the other way round: a new layer takes the id of a Background that was painted on.
    testing::click(&mut app, SECOND, Modifiers::NONE);
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.background().unwrap().id, added);
    assert!(preview(&app).is_none(), "a new layer under an older id starts afresh");
}
