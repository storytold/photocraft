//! #12126: the Patch bar's Normal mode carries Use Pattern and the pattern picker after
//! Transparent, both greyed (the swatch empty) without a selection and live with one;
//! Content-Aware hides both. Clicking Use Pattern runs `paint.patch` with the current pattern.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::i18n::Lang;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The Patch options bar over a grey 80x80 document with a black 40x40 spot at 20,20 —
/// selected when `selection` — with the first library pattern as the current pattern.
fn bar(selection: bool, content_aware: bool) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    if !selection {
        app.run("select.deselect", json!({})).unwrap();
    }
    let pattern = app.session.patterns.items.first().expect("builtin patterns").id.clone();
    app.run("pattern.presets.select", json!({"pattern": pattern})).unwrap();
    app.ui.tool = Tool::Patch;
    app.ui.tool_options.patch_content_aware = content_aware;
    let mut h =
        Harness::builder().with_size(egui::vec2(1700.0, 520.0)).with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default())).build_ui_state(
            |ui, app| {
                let _language = crate::i18n::language_scope(Lang::EN);
                crate::panels::options_bar(app, ui);
                crate::dialogs::run(app, ui);
            },
            app,
        );
    h.run_steps(4);
    h
}

fn centre(app: &PhotocraftApp) -> [f32; 4] {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(40, 40)
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn use_pattern_and_its_picker_are_greyed_without_a_selection() {
    let h = bar(false, false);
    assert!(h.get_by_label("Use Pattern").accesskit_node().is_disabled(), "the button is greyed with no selection");
    let picker = h.query_by_label("Patterns").expect("the pattern picker is still shown");
    assert!(picker.accesskit_node().is_disabled(), "the picker is greyed with no selection");
}

#[test]
fn clicking_use_pattern_patches_the_selection_with_the_current_pattern() {
    let mut h = bar(true, false);
    assert!(!h.get_by_label("Use Pattern").accesskit_node().is_disabled(), "the button is live with a selection");
    assert!(!h.query_by_label("Patterns").expect("the pattern picker").accesskit_node().is_disabled(), "the picker is live with a selection");
    let (before, before_steps) = (centre(h.state()), steps(h.state()));
    assert_eq!(before, [0.0, 0.0, 0.0, 1.0], "the spot starts black");
    h.get_by_label("Use Pattern").click();
    h.run_steps(4);
    assert_eq!(steps(h.state()), before_steps + 1, "one History step");
    assert_ne!(centre(h.state()), before, "the spot was healed with the pattern");
    assert!(h.state().session.active().unwrap().doc.selection.is_some(), "the selection stays");
}

#[test]
fn content_aware_hides_use_pattern_and_the_picker() {
    let h = bar(true, true);
    assert!(h.query_by_label("Use Pattern").is_none(), "no Use Pattern button in Content-Aware");
    assert!(h.query_by_label("Patterns").is_none(), "no pattern picker in Content-Aware");
}
