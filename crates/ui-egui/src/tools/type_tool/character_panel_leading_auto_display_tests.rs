//! The Character panel's leading field on auto leading (#17960): a type layer (or every selected type layer) with
//! auto leading reads "(Auto)" in the field, as the reference application does, not the worked-out size × 120 %; a
//! fixed leading still reads its value, and a number typed or picked from the list, or Auto picked from it, replaces what the field shows.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const FIELD: &str = "Leading";

/// A document with one 48 pt type layer per entry of `leadings` (`None` keeps the layer's auto leading), every one of
/// them selected.
fn layers(leadings: &[Option<f64>]) -> (Box<PhotocraftApp>, Vec<LayerId>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let mut ids = Vec::new();
    for (i, leading) in leadings.iter().enumerate() {
        let y = 120 + 160 * i;
        let made = app.run("type.create", json!({"text": "Lorem", "font": "Inter", "size": 48, "x": 40, "y": y})).unwrap();
        let id = LayerId(made["layer"].as_u64().unwrap());
        if let Some(points) = leading {
            app.run("type.setStyle", json!({"layer": id.0, "leading": points})).unwrap();
        }
        ids.push(id);
    }
    // Select once every layer exists: `type.create` makes the new layer the active one, so selecting layer by layer would
    // leave only the last one selected.
    app.run("layer.select", json!({"layers": ids.iter().map(|id| id.0).collect::<Vec<_>>()})).unwrap();
    for (id, leading) in ids.iter().zip(leadings) {
        assert_eq!(stored_leading(&app, *id).is_none(), leading.is_none(), "layer {id:?} is set up with the leading asked for");
    }
    (app, ids)
}

/// The Character panel alone, as Window › Character shows it.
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

/// The leading of the layer's first run in stored points; `None` is auto leading.
fn stored_leading(app: &PhotocraftApp, id: LayerId) -> Option<f32> {
    let text = super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    text.char_runs()[0].style.leading_pt
}

/// What the leading field reads out: its accessible value.
fn shown(h: &H) -> String {
    h.get_by_role_and_label(Role::SpinButton, FIELD).value().expect("the leading field exposes its value")
}

#[test]
fn auto_leading_reads_auto_and_a_fixed_leading_reads_its_value() {
    let (app, _) = layers(&[None]);
    let h = harness(app);
    let auto = shown(&h);
    assert_eq!(auto, "(Auto)", "a 48 pt layer with auto leading reads (Auto), not the worked-out 57.6 pt");

    let (app, _) = layers(&[Some(60.0)]);
    let h = harness(app);
    let fixed = shown(&h);
    assert!(fixed.contains("60") && fixed.contains("pt"), "a fixed 60 pt leading reads its number and unit: {fixed:?}");
    assert!(!fixed.contains("Auto"), "a fixed leading does not read Auto: {fixed:?}");
    assert_ne!(fixed, auto, "the two layers read differently");
}

#[test]
fn every_selected_layer_on_auto_leading_reads_auto() {
    let (app, ids) = layers(&[None, None]);
    assert_eq!(app.session.active().unwrap().selected_layers().len(), ids.len(), "both type layers are selected");
    let h = harness(app);
    assert_eq!(shown(&h), "(Auto)", "two selected layers on auto leading read (Auto)");
}

#[test]
fn a_typed_number_and_the_auto_row_replace_what_the_field_reads() {
    let (app, ids) = layers(&[None]);
    let id = ids[0];
    let mut h = harness(app);
    assert_eq!(shown(&h), "(Auto)");

    // Focus edits from the worked-out number, as before (not measured in the reference application).
    h.get_by_role_and_label(Role::SpinButton, FIELD).click();
    h.run();
    let editing = shown(&h);
    assert!(!editing.contains("Auto") && editing.chars().any(|c| c.is_ascii_digit()), "focus starts the edit from a number: {editing:?}");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("30".into()));
    h.key_press(Key::Enter);
    h.run();
    let typed = stored_leading(h.state(), id).expect("a typed number sets a fixed leading");
    assert!((typed - 30.0).abs() < 1e-3, "the layer takes the typed leading: {typed}");
    let fixed = shown(&h);
    assert!(fixed.contains("30") && !fixed.contains("Auto"), "the field reads the typed leading: {fixed:?}");

    // The list's Auto row sets auto leading again, and the field reads (Auto) again.
    h.get_by_role_and_label(Role::SpinButton, FIELD).get_by_role_and_label(Role::Button, "Presets").click();
    h.run();
    h.get_by_label("Auto").click();
    h.run();
    assert_eq!(stored_leading(h.state(), id), None, "the Auto row sets auto leading");
    assert_eq!(shown(&h), "(Auto)", "the field reads (Auto) again");
}

#[test]
fn a_number_picked_from_the_list_replaces_auto() {
    let (app, ids) = layers(&[None]);
    let id = ids[0];
    let mut h = harness(app);
    assert_eq!(shown(&h), "(Auto)");

    h.get_by_role_and_label(Role::SpinButton, FIELD).get_by_role_and_label(Role::Button, "Presets").click();
    h.run();
    h.get_by_label("12 pt").click();
    h.run();
    let picked = stored_leading(h.state(), id).expect("a numeric row sets a fixed leading");
    assert!((picked - 12.0).abs() < 1e-3, "the layer takes the picked leading: {picked}");
    let fixed = shown(&h);
    assert!(fixed.contains("12") && !fixed.contains("Auto"), "the field reads the picked leading: {fixed:?}");
}
