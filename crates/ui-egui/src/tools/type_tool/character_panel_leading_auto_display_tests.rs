//! The Character panel's leading field with automatic leading (#17960): a layer, or every selected layer, with auto
//! leading reads "(Auto)" there, not the worked-out size × 120 %; a fixed leading reads its value. A value picked from
//! the leading list or typed into the field replaces "(Auto)" as before.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

const FIELD: &str = "Leading";

/// Type layers at `sizes` with the default (automatic) leading, all selected.
fn layers(sizes: &[u32]) -> (Box<PhotocraftApp>, Vec<LayerId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let ids: Vec<LayerId> = sizes
        .iter()
        .enumerate()
        .map(|(i, size)| {
            let made = app.run("type.create", json!({"text": "Abc", "font": "Inter", "size": size, "x": 40, "y": 80 + i * 120})).unwrap();
            LayerId(made["layer"].as_u64().unwrap())
        })
        .collect();
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer": id.0, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
    (app, ids)
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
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

/// What the leading field reads (its accessible value is the text it shows at rest).
fn shown(h: &Harness<'static, Box<PhotocraftApp>>) -> String {
    h.get_by_role_and_label(Role::SpinButton, FIELD).value().unwrap_or_default()
}

/// The leading of the layer's first run, in points; `None` is automatic.
fn leading(app: &PhotocraftApp, id: LayerId) -> Option<f32> {
    let text = super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    text.char_runs()[0].style.leading_pt
}

#[test]
fn auto_leading_reads_auto_and_a_fixed_leading_its_value() {
    let (app, ids) = layers(&[48]);
    assert_eq!(leading(&app, ids[0]), None, "a new layer has automatic leading");
    let mut h = harness(app);
    let auto = shown(&h);
    assert_eq!(auto, "(Auto)", "auto leading at 48 pt reads (Auto), not the worked-out 57.6 pt");

    h.state_mut().run("type.setStyle", json!({"layer": ids[0].0, "leading": 60})).unwrap();
    h.run();
    let fixed = shown(&h);
    assert!(fixed.contains("60"), "a fixed leading reads its value: {fixed:?}");
    assert!(!fixed.contains("Auto") && !fixed.contains('('), "and no Auto word: {fixed:?}");
}

#[test]
fn every_selected_layer_with_auto_leading_reads_auto() {
    for sizes in [[48, 48], [24, 48]] {
        let (app, ids) = layers(&sizes);
        assert!(ids.iter().all(|id| leading(&app, *id).is_none()));
        let h = harness(app);
        assert_eq!(shown(&h), "(Auto)", "auto leading over layers at {sizes:?} pt reads (Auto)");
    }
}

#[test]
fn a_typed_value_replaces_auto() {
    let (app, ids) = layers(&[48]);
    let mut h = harness(app);
    h.get_by_role_and_label(Role::SpinButton, FIELD).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("30".into()));
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(leading(h.state(), ids[0]), Some(30.0), "the typed number sets a fixed leading");
    let now = shown(&h);
    assert!(now.contains("30") && !now.contains("Auto"), "the field reads the typed value: {now:?}");
}

#[test]
fn a_value_picked_from_the_list_replaces_auto() {
    let (app, ids) = layers(&[48]);
    let mut h = harness(app);
    h.get_by_role_and_label(Role::SpinButton, FIELD).get_by_role_and_label(Role::Button, "Presets").click();
    h.run();
    super::super::canvas_tests::reveal(&mut h, "36 pt");
    h.get_by_label("36 pt").click();
    h.run();
    assert_eq!(leading(h.state(), ids[0]), Some(36.0), "the picked row sets a fixed leading");
    let now = shown(&h);
    assert!(now.contains("36") && !now.contains("Auto"), "the field reads the picked value: {now:?}");
}
