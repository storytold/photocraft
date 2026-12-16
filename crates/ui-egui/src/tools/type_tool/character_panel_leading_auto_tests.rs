//! MISSING-FEATURE-CHARACTER-PANEL-LEADING-TYPED-AUTO (#17866): "Auto" typed into the Character panel's leading field
//! (any letter case) + Enter sets automatic leading on every selected type layer in one history state, and the field
//! then shows what the leading list's Auto row leaves it showing. Numbers keep setting a fixed leading.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Two selected type layers, both with a fixed 70.87 pt leading.
fn two_layers() -> (Box<PhotocraftApp>, [LayerId; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let mut ids = [LayerId(0); 2];
    for (i, y) in [80, 300].into_iter().enumerate() {
        let made = app.run("type.create", json!({"text": "Hello", "size": 24, "x": 40, "y": y})).unwrap();
        ids[i] = LayerId(made["layer"].as_u64().unwrap());
        app.run("type.setStyle", json!({"layer": ids[i].0, "leading": 70.87})).unwrap();
    }
    app.run("layer.select", json!({"layer": ids[0].0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": ids[1].0, "mode": "add"})).unwrap();
    (app, ids)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1200.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Each layer's leading: `None` is automatic.
fn leading(app: &PhotocraftApp, ids: [LayerId; 2]) -> [Option<f32>; 2] {
    let doc = &app.session.active().unwrap().doc;
    ids.map(|id| super::super::text_layer(doc, id).unwrap().char_runs()[0].style.leading_pt)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn shown(h: &H) -> String {
    h.get_by_role_and_label(Role::SpinButton, "Leading").value().unwrap_or_default()
}

/// Selects the leading field's text, types `text` and commits it with Enter.
fn enter(h: &mut H, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Leading").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// What the field shows once both layers' leading is automatic, set the command's way.
fn auto_shown() -> String {
    let (mut app, ids) = two_layers();
    for id in ids {
        app.run("type.setStyle", json!({"layer": id.0, "leading": "auto"})).unwrap();
    }
    shown(&harness(app))
}

#[test]
fn auto_typed_in_any_letter_case_sets_automatic_leading_on_every_selected_layer_in_one_history_state() {
    let wanted = auto_shown();
    for typed in ["Auto", "auto", "AUTO"] {
        let (app, ids) = two_layers();
        assert_eq!(leading(&app, ids), [Some(70.87); 2], "{typed}: fixed leading to start from");
        let steps = history(&app);
        let mut h = harness(app);
        assert_ne!(shown(&h), wanted, "{typed}: the field shows the fixed leading first");
        enter(&mut h, typed);
        assert_eq!(leading(h.state(), ids), [None; 2], "{typed}: both layers take automatic leading");
        assert_eq!(history(h.state()), steps + 1, "{typed}: one history state");
        // Auto reads "(Auto)" at rest; a focused field edits from the worked-out number (craft-libs, main's #4454, which
        // the pin takes over #17900/#17960): the focus leaves the field after the commit, as a click elsewhere does.
        h.ctx.memory_mut(|memory| memory.stop_text_input());
        h.run_steps(3);
        assert_eq!(leading(h.state(), ids), [None; 2], "{typed}: leaving the field keeps automatic leading");
        assert_eq!(shown(&h), wanted, "{typed}: the field shows the automatic leading as the Auto row leaves it");
    }
}

#[test]
fn a_typed_number_still_sets_a_fixed_leading() {
    let (app, ids) = two_layers();
    let mut h = harness(app);
    enter(&mut h, "36");
    assert_eq!(leading(h.state(), ids), [Some(36.0); 2], "36 sets a fixed 36 pt leading");
}
