//! #17902: the real native Type editor chords take 1/5 pt for leading and baseline, retaining 20/100 tracking/kern.
use craft::text::ui::editor::{StyleKey, TextEditorHost, TextSelection};
use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use photocraft_doc::text::CharStyle;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::{self, text_layer};

const TEXT: &str = "ABCDEFGH\nIJKLMNOP";

fn editing(vertical: bool, auto: f32) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    let made = app
        .run(
            "type.create",
            json!({"text": TEXT, "x": 50, "y": 100, "size": 48,
        "orientation": if vertical { "vertical" } else { "horizontal" }}),
        )
        .unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("type.setStyle", json!({"layer": id.0, "autoLeading": auto})).unwrap();
    app.sync_views();
    type_tool::commit_tests::edit_active(&mut app);
    (app, id)
}

/// A key through the window host and the app's key route, as the platform's reaches the focused editor.
fn key(app: &mut PhotocraftApp, key: Key, modifiers: Modifiers) {
    testing::key(app, key, modifiers);
}

fn styles(app: &PhotocraftApp, id: LayerId) -> Vec<CharStyle> {
    text_layer(&app.session.active().unwrap().doc, id).unwrap().char_runs().into_iter().map(|r| r.style).collect()
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.0001, "{actual} != {expected}");
}

#[test]
fn native_leading_chords_start_from_effective_auto_and_take_one_or_five_points() {
    // A non-default paragraph factor catches implementations that hard-code 120% or the initial 57.6 pt.
    for auto in [120.0, 150.0] {
        let (mut app, id) = editing(false, auto);
        let chords = [(Key::ArrowUp, false, -1.0), (Key::ArrowDown, false, 1.0), (Key::ArrowUp, true, -5.0), (Key::ArrowDown, true, 5.0)];
        for (index, (key, far, delta)) in chords.into_iter().enumerate() {
            if index != 0 {
                // Each chord must start from automatic leading, not the previous chord's explicit value.
                app.run("type.setStyle", json!({"layer": id.0, "leading": "auto"})).unwrap();
            }
            let t = text_layer(&app.session.active().unwrap().doc, id).unwrap();
            let effective = t.char_runs()[0].style.size_pt * t.paragraph_runs()[0].style.auto_leading;
            assert!(styles(&app, id).iter().all(|s| s.leading_pt.is_none()));
            let mods = Modifiers::ALT | if far { Modifiers::COMMAND } else { Modifiers::NONE };
            self::key(&mut app, key, mods);
            for style in styles(&app, id) {
                close(style.leading_pt.expect("the key switches auto leading off"), effective + delta);
                assert_eq!((style.tracking, style.baseline_shift_pt), (0.0, 0.0));
            }
            assert_eq!(app.ui.text_edit.as_ref().unwrap().caret.max(app.ui.text_edit.as_ref().unwrap().anchor), TEXT.chars().count());
        }
    }
}

#[test]
fn native_baseline_chords_raise_and_lower_by_one_or_five_points() {
    let (mut app, id) = editing(false, 120.0);
    for (key, far, expected) in [(Key::ArrowUp, false, 1.0), (Key::ArrowDown, false, 0.0), (Key::ArrowUp, true, 5.0), (Key::ArrowDown, true, 0.0)] {
        self::key(&mut app, key, Modifiers::ALT | Modifiers::SHIFT | if far { Modifiers::COMMAND } else { Modifiers::NONE });
        for style in styles(&app, id) {
            close(style.baseline_shift_pt, expected);
            assert!(style.leading_pt.is_none());
        }
    }
}

#[test]
fn native_leading_and_baseline_keep_fine_steps_across_unrelated_styles() {
    let (mut app, id) = editing(false, 120.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 1], "fauxBold": true, "kerning": 20})).unwrap();
    app.run("type.setStyle", json!({"layer": id.0, "range": [9, 17], "align": "center"})).unwrap();
    self::key(&mut app, Key::ArrowDown, Modifiers::ALT);
    self::key(&mut app, Key::ArrowUp, Modifiers::ALT | Modifiers::SHIFT | Modifiers::COMMAND);

    let runs = styles(&app, id);
    assert!(runs[0].faux_bold && !runs.last().unwrap().faux_bold);
    close(runs[0].kern, 20.0);
    for style in runs {
        close(style.leading_pt.unwrap(), 48.0 * 1.2 + 1.0);
        close(style.baseline_shift_pt, 5.0);
    }
}

#[test]
fn only_the_metric_being_stepped_can_make_its_selection_mixed() {
    let selection = TextSelection::new(0, TEXT.chars().count());
    let (mut app, id) = editing(false, 120.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 3], "baselineShift": 7})).unwrap();
    let mut host = super::LayerHost::new(&mut app, id);
    assert!(host.style_key(StyleKey::Leading(2.0), selection));
    assert!(host.style_key(StyleKey::BaselineShift(10.0), selection));
    let runs = styles(&app, id);
    assert_eq!((runs[0].baseline_shift_pt, runs.last().unwrap().baseline_shift_pt), (17.0, 10.0));
    for style in runs {
        close(style.leading_pt.unwrap(), 48.0 * 1.2 + 1.0);
    }

    let (mut app, id) = editing(false, 120.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [9, 17], "autoLeading": 150})).unwrap();
    let mut host = super::LayerHost::new(&mut app, id);
    assert!(host.style_key(StyleKey::Leading(2.0), selection));
    assert!(host.style_key(StyleKey::BaselineShift(10.0), selection));
    let runs = styles(&app, id);
    close(runs[0].leading_pt.unwrap(), 48.0 * 1.2 + 2.0);
    close(runs.last().unwrap().leading_pt.unwrap(), 48.0 * 1.5 + 2.0);
    assert!(runs.iter().all(|style| style.baseline_shift_pt == 5.0));
}

#[test]
fn size_only_changes_the_leading_step_for_auto_leading() {
    let selection = TextSelection::new(0, TEXT.chars().count());
    let (mut app, id) = editing(false, 120.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 3], "size": 40})).unwrap();
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::Leading(2.0), selection));
    let runs = styles(&app, id);
    close(runs[0].leading_pt.unwrap(), 40.0 * 1.2 + 2.0);
    close(runs.last().unwrap().leading_pt.unwrap(), 48.0 * 1.2 + 2.0);

    app.run("type.setStyle", json!({"layer": id.0, "leading": 60})).unwrap();
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::Leading(2.0), selection));
    assert!(styles(&app, id).iter().all(|style| style.leading_pt == Some(61.0)));
}

#[test]
fn native_tracking_and_caret_kerning_keep_twenty_and_one_hundred() {
    let (mut app, id) = editing(false, 120.0);
    for (key, far, expected) in [(Key::ArrowRight, false, 20.0), (Key::ArrowLeft, false, 0.0), (Key::ArrowRight, true, 100.0), (Key::ArrowLeft, true, 0.0)] {
        self::key(&mut app, key, Modifiers::ALT | if far { Modifiers::COMMAND } else { Modifiers::NONE });
        assert!(styles(&app, id).iter().all(|style| style.tracking == expected));
    }
    let ed = app.ui.text_edit.as_mut().unwrap();
    ed.caret = 1;
    ed.anchor = 1;
    for (key, far, expected) in [(Key::ArrowRight, false, 20.0), (Key::ArrowLeft, false, 0.0), (Key::ArrowRight, true, 100.0), (Key::ArrowLeft, true, 0.0)] {
        self::key(&mut app, key, Modifiers::ALT | if far { Modifiers::COMMAND } else { Modifiers::NONE });
        close(styles(&app, id)[0].kern, expected);
        assert!(styles(&app, id).iter().all(|style| style.tracking == 0.0));
    }
}

#[test]
fn host_keeps_unmeasured_vertical_and_mixed_selection_steps() {
    let selection = TextSelection::new(0, TEXT.chars().count());
    let (mut app, id) = editing(true, 120.0);
    let effective = 48.0 * 1.2;
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::Leading(2.0), selection));
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::BaselineShift(10.0), selection));
    for style in styles(&app, id) {
        close(style.leading_pt.unwrap(), effective + 2.0);
        close(style.baseline_shift_pt, 10.0);
    }

    let (mut app, id) = editing(false, 120.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [0, 3], "leading": 60, "baselineShift": 7})).unwrap();
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::Leading(2.0), selection));
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::BaselineShift(10.0), selection));
    let runs = styles(&app, id);
    assert_eq!((runs[0].leading_pt, runs[0].baseline_shift_pt), (Some(62.0), 17.0));
    close(runs.last().unwrap().leading_pt.unwrap(), effective + 2.0);
    close(runs.last().unwrap().baseline_shift_pt, 10.0);
}

#[test]
fn only_runs_within_the_selection_decide_whether_the_metric_step_is_mixed() {
    let (mut app, id) = editing(false, 120.0);
    app.run("type.setStyle", json!({"layer": id.0, "range": [9, 17], "leading": 80, "autoLeading": 150})).unwrap();
    let first_line = TextSelection::new(0, 8);
    assert!(super::LayerHost::new(&mut app, id).style_key(StyleKey::Leading(2.0), first_line));
    let runs = styles(&app, id);
    close(runs[0].leading_pt.unwrap(), 48.0 * 1.2 + 1.0);
    assert_eq!(runs.last().unwrap().leading_pt, Some(80.0));
}
