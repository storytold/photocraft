//! Bare-caret size and baseline-shift keys apply only to the characters typed next (#17903).
//! Leading with a bare caret keeps doing nothing; a selection or an unedited layer still resizes
//! immediately.

use craft::text::ui::editor::{CaretAffinity, TextEditorHost as _};
use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

const TEXT: &str = "ABCDEFGH\nIJKLMNOP";

/// The app with a 400 × 300 document.
fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app
}

/// Adds a 48 pt point type layer holding `text`, which becomes the active one.
fn add_text(app: &mut PhotocraftApp, text: &str) -> u64 {
    app.run("type.create", json!({"text": text, "size": 48, "x": 40, "y": 120})).unwrap()["layer"].as_u64().unwrap()
}

fn edit_at_caret(app: &mut PhotocraftApp, caret: usize) {
    edit_active(app);
    let ed = app.ui.text_edit.as_mut().expect("the edit is open");
    (ed.anchor, ed.caret) = (caret, caret);
    // The editor's keys reach it from the second pass after it takes the keyboard.
    testing::frame(app);
}

fn runs(app: &PhotocraftApp, id: u64) -> Vec<(String, f32, f32, Option<f32>)> {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content else {
        panic!("not a type layer");
    };
    let mut at = 0usize;
    t.char_runs()
        .into_iter()
        .map(|r| {
            let s = t.text[at..at + r.len].to_string();
            at += r.len;
            (s, r.style.size_pt, r.style.baseline_shift_pt, r.style.leading_pt)
        })
        .collect()
}

#[test]
fn bare_caret_size_keys_apply_only_to_newly_typed_characters() {
    let cases = [
        ("Cmd+Shift+.", Modifiers::COMMAND | Modifiers::SHIFT, Key::Period, 49.0f32),
        ("Cmd+Shift+,", Modifiers::COMMAND | Modifiers::SHIFT, Key::Comma, 47.0f32),
        ("Cmd+Alt+Shift+.", Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::Period, 58.0f32),
        ("Cmd+Alt+Shift+,", Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::Comma, 38.0f32),
    ];
    let mut app = new_app();
    for (label, mods, key, want) in cases {
        let id = add_text(&mut app, TEXT);
        edit_at_caret(&mut app, 4);

        testing::key(&mut app, key, mods);
        assert_eq!(runs(&app, id), vec![("ABCDEFGH\nIJKLMNOP".into(), 48.0, 0.0, None)], "{label}: existing text stays 48 pt before typing");

        crate::tools::type_tool::host::type_text(&mut app, "X");
        super::commit(&mut app);
        assert_eq!(
            runs(&app, id),
            vec![("ABCD".into(), 48.0, 0.0, None), ("X".into(), want, 0.0, None), ("EFGH\nIJKLMNOP".into(), 48.0, 0.0, None),],
            "{label}: only the typed X takes the new size"
        );
    }
}

/// #34075: the size fields show points after the layer's scale. 30 pt at 65 % shows 19.5, which converts back to a
/// little more than 30.
#[test]
fn a_size_entered_at_a_caret_of_a_scaled_layer_is_stored_in_the_layers_points() {
    let mut app = new_app();
    let id = add_text(&mut app, TEXT);
    let scale = json!({"layer": id, "transform": [0.65, 0.0, 0.0, 0.65, 40.0, 120.0]});
    app.run("type.edit", scale).unwrap();
    app.run("type.setStyle", json!({"layer": id, "size": 30})).unwrap();
    edit_at_caret(&mut app, 4);
    let enter = |app: &mut PhotocraftApp, size: f64| {
        super::super::defaults::apply(app, json!({"size": size, "metricsAsShown": true}), None);
    };

    enter(&mut app, 39.0);
    assert!(app.ui.type_insertion_style.is_some(), "the new size waits at the caret");
    enter(&mut app, 19.5);
    assert!(app.ui.type_insertion_style.is_none(), "the size the text has leaves nothing waiting");

    enter(&mut app, 39.0);
    enter(&mut app, photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT);
    crate::tools::type_tool::host::type_text(&mut app, "X");
    super::commit(&mut app);
    let after = runs(&app, id);
    assert_eq!((after[0].0.as_str(), after[0].1), ("ABCD", 30.0), "the text keeps its size");
    assert_eq!(after[1].0, "X");
    assert!((after[1].1 - 60.0).abs() < 0.01, "a size too large for the layer leaves the one that waits: {after:?}");
}

#[test]
fn reset_paragraph_keeps_the_size_chosen_at_a_bare_caret() {
    let mut app = new_app();
    let id = add_text(&mut app, TEXT);
    edit_at_caret(&mut app, 4);
    testing::key(&mut app, Key::Period, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(app.ui.type_insertion_style.is_some(), "the size is pending before the reset");

    let ctx = testing::ctx(&app);
    crate::menus::invoke(&mut app, &ctx, "type.resetParagraph", json!({})).unwrap();
    assert!(crate::tools::type_tool::insertion_style::pending(&app).is_some(), "the reset keeps the pending size");

    crate::tools::type_tool::host::type_text(&mut app, "X");
    super::commit(&mut app);
    assert_eq!(
        runs(&app, id),
        vec![("ABCD".into(), 48.0, 0.0, None), ("X".into(), 49.0, 0.0, None), ("EFGH\nIJKLMNOP".into(), 48.0, 0.0, None)],
        "only the typed X takes the chosen size"
    );
}

#[test]
fn bare_caret_baseline_shift_keys_apply_only_to_newly_typed_characters() {
    let mut app = new_app();
    for baseline in ["normal", "superscript"] {
        check_bare_caret_baseline_shift(&mut app, baseline);
    }
}

fn check_bare_caret_baseline_shift(app: &mut PhotocraftApp, baseline: &str) {
    let id = add_text(app, TEXT);
    app.run("type.setStyle", json!({"layer": id, "baseline": baseline})).unwrap();
    edit_at_caret(app, 4);

    let caret_top =
        |app: &mut PhotocraftApp, at| crate::tools::type_tool::host::LayerHost::new(app, LayerId(id)).caret(at, CaretAffinity::Downstream).unwrap().top.y;
    let initial = caret_top(app, 4);
    let neighbor = caret_top(app, 3);
    testing::key(app, Key::ArrowUp, Modifiers::SHIFT | Modifiers::ALT);
    let raised = caret_top(app, 4);
    assert!(raised < initial, "{baseline}: the caret rises before typing X");
    assert_eq!(caret_top(app, 3), neighbor, "{baseline}: the caret before D stays put");
    assert_eq!(runs(app, id), vec![("ABCDEFGH\nIJKLMNOP".into(), 48.0, 0.0, None)], "existing text keeps baseline shift 0");

    crate::tools::type_tool::host::type_text(app, "X");
    assert!((caret_top(app, 5) - raised).abs() < 0.001, "{baseline}: typing X keeps the displayed baseline");
    let after_x = runs(app, id);
    assert_eq!(after_x.len(), 3, "X has its own run: {after_x:?}");
    assert_eq!(after_x[0].0, "ABCD");
    assert_eq!(after_x[0].2, 0.0);
    assert_eq!(after_x[1].0, "X");
    assert_eq!(after_x[1].2, 1.0, "one press shifts X up by 1 pt, as measured");
    let up = after_x[1].2;
    assert_eq!(after_x[2].0, "EFGH\nIJKLMNOP");
    assert_eq!(after_x[2].2, 0.0);

    // Step down twice at the new caret and type Y: Y drops below 0 while X keeps its positive shift.
    testing::key(app, Key::ArrowDown, Modifiers::SHIFT | Modifiers::ALT);
    testing::key(app, Key::ArrowDown, Modifiers::SHIFT | Modifiers::ALT);
    let lowered = caret_top(app, 5);
    assert!(lowered > initial, "{baseline}: the caret drops below its original baseline before typing Y");
    crate::tools::type_tool::host::type_text(app, "Y");
    super::commit(app);
    assert!((caret_top(app, 6) - lowered).abs() < 0.001, "{baseline}: the caret matches Y's committed baseline");
    let after_y = runs(app, id);
    assert_eq!(after_y.len(), 4, "X and Y each have their own shift: {after_y:?}");
    assert_eq!(after_y[1].2, up, "X keeps its shift");
    assert_eq!(after_y[2].0, "Y");
    assert_eq!(after_y[2].2, -1.0, "two presses down from +1 give Y -1 pt");
    assert_eq!(after_y[3].2, 0.0, "rest of the text stays at zero");
}

#[test]
fn bare_caret_metric_keys_keep_the_other_metric_outside_the_authored_range() {
    let cases = [
        (Modifiers::COMMAND | Modifiers::SHIFT, Key::Period, (48.0, 5001.0), (49.0, 5001.0)),
        (Modifiers::SHIFT | Modifiers::ALT, Key::ArrowUp, (1536.0, 0.0), (1536.0, 1.0)),
    ];
    let mut app = new_app();
    for (mods, key, (size, shift), (new_size, new_shift)) in cases {
        // One existing glyph on each side of the caret is enough to check all three runs.
        let id = add_text(&mut app, "AB");
        app.session
            .edit("Imported type metrics", |doc, _| {
                let LayerContent::Text(t) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("text layer") };
                t.runs = t.char_runs();
                t.runs[0].style.size_pt = size;
                t.runs[0].style.baseline_shift_pt = shift;
                t.sync_summary();
                Ok(())
            })
            .unwrap();
        edit_at_caret(&mut app, 1);
        testing::key(&mut app, key, mods);
        assert_eq!(runs(&app, id), vec![("AB".into(), size, shift, None)]);
        crate::tools::type_tool::host::type_text(&mut app, "X");
        super::commit(&mut app);
        assert_eq!(runs(&app, id), vec![("A".into(), size, shift, None), ("X".into(), new_size, new_shift, None), ("B".into(), size, shift, None)]);
    }
}

#[test]
fn bare_caret_leading_keeps_doing_nothing() {
    let mut app = new_app();
    let id = add_text(&mut app, TEXT);
    edit_at_caret(&mut app, 4);

    for key in [Key::ArrowDown, Key::ArrowUp] {
        testing::key(&mut app, key, Modifiers::ALT);
        let ed = app.ui.text_edit.as_ref().expect("the edit is open");
        assert_eq!((ed.anchor, ed.caret), (4, 4), "{key:?} does not move the caret");
    }
    assert!(app.ui.type_insertion_style.is_none(), "leading sets no pending style");
    crate::tools::type_tool::host::type_text(&mut app, "X");
    super::commit(&mut app);
    assert_eq!(runs(&app, id), vec![("ABCDXEFGH\nIJKLMNOP".into(), 48.0, 0.0, None)], "auto leading stays untouched");

    // With a selection both keys work on this host.
    edit_at_caret(&mut app, 4);
    app.ui.text_edit.as_mut().expect("the edit is open").anchor = 0;
    testing::frame(&mut app);
    let mut press = |key| {
        testing::key(&mut app, key, Modifiers::ALT);
        let after = runs(&app, id);
        assert!(after[0].0 == "ABCD" && after[1..].iter().all(|run| run.3.is_none()), "only the selection steps: {after:?}");
        after[0].3.expect("the key steps the leading")
    };
    let down = press(Key::ArrowDown);
    assert!(press(Key::ArrowUp) < down, "Alt+Up leaves less leading than Alt+Down");
}
