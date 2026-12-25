//! The Hyphenation dialog (#29152) through its panel menu row and its control-channel fields.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::*;
use crate::new_layer_ui::testing::{fields, top};
use crate::tools::type_tool::text_layer;

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app
}

/// A two-paragraph type layer.
fn text(app: &mut PhotocraftApp) -> LayerId {
    let made = app.run("type.create", json!({"text": "First\nSecond", "x": 40, "y": 80})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// Opens the dialog from the Paragraph panel's menu.
fn open_dialog(app: &mut PhotocraftApp) -> DialogId {
    let entry = crate::panels::registry::entry("paragraph").unwrap();
    let rows = (entry.rows)(app);
    let [PanelRow::Command(command)] = &rows[..] else { panic!("one row: Hyphenation...") };
    let ctx = app.ctx().clone();
    assert!((entry.run)(app, &ctx, command));
    top(app)
}

/// Sets `field` through the control surface.
fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    crate::new_layer_ui::testing::set(app, id, field, value)?;
    crate::dialogs::take_results(app, &ctx);
    Ok(())
}

fn ok(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// What `get` says of each paragraph.
fn each<T>(app: &PhotocraftApp, id: LayerId, get: impl Fn(&ParagraphStyle) -> T) -> Vec<T> {
    let t = text_layer(&app.session.active().unwrap().doc, id).unwrap();
    let runs = t.paragraph_runs();
    photocraft_text::layout::split_paragraphs(&t.text)
        .into_iter()
        .map(|p| {
            let mut end = 0;
            let run = runs.iter().find(|r| {
                end += r.len;
                p.start < end
            });
            get(&run.unwrap().style)
        })
        .collect()
}

/// Each paragraph's hyphenation switch, word length and zone.
fn stored(app: &PhotocraftApp, id: LayerId) -> Vec<(bool, f64, f64)> {
    each(app, id, |p| (p.hyphenate, (LIMITS[0].get)(p), (LIMITS[4].get)(p)))
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn ok_sets_every_paragraph_of_the_selected_layers_in_one_step_and_leaves_mixed_values() {
    let mut app = new_app();
    let layers = [text(&mut app), text(&mut app)];
    app.run("type.setStyle", json!({"layer": layers[0].0, "range": [0, 1], "hyphenateWordSize": 9})).unwrap();
    app.run("layer.select", json!({"layer": layers[0].0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": layers[1].0, "mode": "add"})).unwrap();
    let (before, words) = (steps(&app), stored(&app, layers[0]).iter().map(|s| s.1).collect::<Vec<_>>());

    let id = open_dialog(&mut app);
    assert!(fields(&app, id).is_mixed("hyphenateWordSize"));
    set(&mut app, id, "hyphenate", json!(true)).unwrap();
    set(&mut app, id, "hyphenationZone", json!(5)).unwrap();
    ok(&mut app, id);

    assert_eq!(steps(&app), before + 1);
    for layer in layers {
        assert!(stored(&app, layer).iter().all(|&(on, _, zone)| on && zone == 60.0), "5 picas are 60 points: {:?}", stored(&app, layer));
    }
    assert_eq!(stored(&app, layers[0]).iter().map(|s| s.1).collect::<Vec<_>>(), words, "the mixed word length stays per paragraph");
}

#[test]
fn an_edit_previews_and_changes_only_the_carets_paragraph() {
    let mut app = new_app();
    let id = text(&mut app);
    app.ui.tool = crate::state::Tool::Type;
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the layer is edited");
    (ed.caret, ed.anchor) = (8, 8);
    let (before, untouched) = (steps(&app), stored(&app, id));

    let shown = |app: &mut PhotocraftApp| crate::type_font_preview::display_doc(app, 0).map(|(doc, _)| (*text_layer(&doc, id).unwrap()).clone());
    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, "hyphenate", json!(true)).unwrap();
    let preview = shown(&mut app).expect("the canvas previews the dialog");
    assert!(preview.paragraph_runs().last().unwrap().style.hyphenate);
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert!(shown(&mut app).is_none(), "Cancel ends the preview");
    assert_eq!((steps(&app), stored(&app, id)), (before, untouched));
    assert!(app.ui.text_edit.is_some(), "the edit goes on");

    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, "hyphenate", json!(true)).unwrap();
    ok(&mut app, dialog);
    assert_eq!(stored(&app, id).iter().map(|s| s.0).collect::<Vec<_>>(), [false, true]);
    assert!(app.ui.text_edit.is_some());
    crate::type_tool::commit(&mut app);
    let entries = app.session.active().unwrap().history.entries();
    assert_eq!((steps(&app), entries.last().map(String::as_str)), (before + 1, Some("Edit Type Layer")));
}

#[test]
fn without_a_type_layer_it_sets_the_next_types_values() {
    let mut app = new_app();
    let before = steps(&app);
    let id = open_dialog(&mut app);
    set(&mut app, id, "hyphenate", json!(true)).unwrap();
    set(&mut app, id, "hyphenateWordSize", json!(8)).unwrap();
    ok(&mut app, id);
    assert_eq!(steps(&app), before, "no history state");

    let id = open_dialog(&mut app);
    assert_eq!(fields(&app, id).number("hyphenateWordSize"), Some(8.0), "it opens on them again");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    let new = defaults::default_style_params(&app, &app.ui.tool_options);
    assert_eq!((&new["hyphenate"], &new["hyphenateWordSize"]), (&Value::from(true), &json!(9.0)), "a word needs more letters than the stored length");
}

#[test]
fn values_the_fields_show_differently_are_mixed_and_stay_as_stored_unless_edited() {
    let mut app = new_app();
    let id = text(&mut app);
    // No limit (0) and a limit of 2 show alike; a zone of 40 points is not a whole number of picas.
    app.run("type.setStyle", json!({"layer": id.0, "hyphenationZone": 40})).unwrap();
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 1], "hyphenateLimit": 2})).unwrap();
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let limits = |app: &PhotocraftApp| each(app, id, |p| (p.hyphenate_limit, p.hyphenation_zone));
    assert_eq!(limits(&app), [(2, 40.0), (0, 40.0)]);

    let dialog = open_dialog(&mut app);
    assert!(fields(&app, dialog).is_mixed("hyphenateLimit"), "stored 0 and 2 are not one value");
    set(&mut app, dialog, "hyphenate", json!(true)).unwrap();
    ok(&mut app, dialog);
    assert_eq!(limits(&app), [(2, 40.0), (0, 40.0)], "what was not edited stays as stored");

    let dialog = open_dialog(&mut app);
    set(&mut app, dialog, "hyphenationZone", json!(4)).unwrap();
    ok(&mut app, dialog);
    assert_eq!(limits(&app), [(2, 48.0), (0, 48.0)], "an edited value is stored");
}
