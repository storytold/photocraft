//! #17530: Classic Gradient keys obey the existing document-specific dropdown, without changing Live or Indexed.

use craft::ui::patterns::blend_keys::BlendStep;
use egui::{Key, Modifiers};
use photocraft_doc::BlendMode;
use serde_json::json;

use super::mode_entries;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::input::blend_keys::{fired, test_fired};
use crate::state::Tool;

fn app(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app
}

fn letter(app: &mut PhotocraftApp, key: Key) {
    testing::key(app, key, Modifiers { shift: true, alt: true, ..Modifiers::NONE });
}

fn layer_mode(app: &PhotocraftApp) -> BlendMode {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().blend
}

#[test]
fn native_classic_letters_cannot_select_a_document_greyed_mode_or_change_the_layer() {
    for (mode, depth, key) in [("rgb", 32, Key::S), ("lab", 8, Key::K), ("grayscale", 8, Key::U)] {
        let mut app = app(mode, depth);
        app.ui.tool_options.gradient_blend_mode = BlendMode::Multiply;
        let (before, history) = (layer_mode(&app), app.session.active().unwrap().history.past_len());
        letter(&mut app, key);
        assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Multiply, "{mode} {depth}: rejected letter keeps the current mode");
        assert_eq!(layer_mode(&app), before, "a rejected tool shortcut must not fall through to the layer");
        assert_eq!(app.session.active().unwrap().history.past_len(), history);
        assert_eq!(app.ui.tool, Tool::Gradient, "the letter must not switch tools");
    }
}

#[test]
fn native_classic_steps_skip_document_greyed_rows_in_both_directions() {
    for (mode, depth, before, after) in [
        ("rgb", 32, BlendMode::Multiply, BlendMode::DarkerColor),
        ("lab", 8, BlendMode::Dissolve, BlendMode::Multiply),
        ("grayscale", 8, BlendMode::LinearBurn, BlendMode::Lighten),
    ] {
        let mut app = app(mode, depth);
        app.ui.tool_options.gradient_blend_mode = before;
        testing::key(&mut app, Key::Equals, Modifiers::SHIFT);
        assert_eq!(app.ui.tool_options.gradient_blend_mode, after, "{mode} {depth}: step over the disabled rows");
        testing::key(&mut app, Key::Minus, Modifiers::SHIFT);
        assert_eq!(app.ui.tool_options.gradient_blend_mode, before, "{mode} {depth}: reverse over the same disabled rows");
    }
}

#[test]
fn every_classic_letter_and_step_uses_the_existing_dropdown_document_rules() {
    for (mode, depth) in [("rgb", 32), ("lab", 8), ("grayscale", 8)] {
        let mut app = app(mode, depth);
        let rows = mode_entries(&app);
        for entry in &rows {
            let Some(Some(mode)) = entry.value().copied() else { continue };
            let Some(shortcut) = crate::panels::blend_shortcut(mode) else { continue };
            app.ui.tool_options.gradient_blend_mode = BlendMode::Normal;
            assert!(fired(&mut app, &test_fired(shortcut.into())));
            assert_eq!(app.ui.tool_options.gradient_blend_mode, if entry.is_enabled() { mode } else { BlendMode::Normal }, "{shortcut:?}");
        }
        let allowed: Vec<_> = rows.iter().filter(|row| row.is_enabled()).filter_map(|row| row.value().copied().flatten()).collect();
        assert_eq!(allowed.first(), Some(&BlendMode::Normal));
        for step in [BlendStep::Next, BlendStep::Previous] {
            app.ui.tool_options.gradient_blend_mode = BlendMode::Normal;
            for at in 1..=allowed.len() {
                assert!(fired(&mut app, &test_fired(step.into())));
                let index = if step == BlendStep::Next { at % allowed.len() } else { (allowed.len() - at) % allowed.len() };
                assert_eq!(app.ui.tool_options.gradient_blend_mode, allowed[index], "{mode} {depth}: {step:?} follows the dropdown");
            }
        }
    }
}

#[test]
fn permissive_documents_keep_native_classic_letter_shortcuts() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("cmyk", 8)] {
        let mut app = app(mode, depth);
        letter(&mut app, Key::S);
        assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Screen, "{mode} {depth}");
    }
}

#[test]
fn live_gradient_letters_keep_their_existing_document_independent_behavior() {
    let mut app = app("rgb", 32);
    app.ui.tool_options.gradient_classic = false;
    letter(&mut app, Key::S);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Screen);
}

#[test]
fn indexed_classic_keeps_threshold_and_dissolve_while_live_keeps_other_modes() {
    let mut app = app("rgb", 8);
    app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    letter(&mut app, Key::M);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Normal);
    testing::key(&mut app, Key::Equals, Modifiers::SHIFT);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Dissolve);
    testing::key(&mut app, Key::Equals, Modifiers::SHIFT);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Normal);
    app.ui.tool_options.gradient_classic = false;
    letter(&mut app, Key::M);
    assert_eq!(app.ui.tool_options.gradient_blend_mode, BlendMode::Multiply);
}

#[test]
fn the_document_gradient_gate_does_not_change_other_tools_shortcuts() {
    let mut app = app("rgb", 32);
    app.ui.tool = Tool::CloneStamp;
    letter(&mut app, Key::S);
    assert_eq!(crate::input::blend_keys::tool_mode(&mut app), Some(BlendMode::Screen));
}
