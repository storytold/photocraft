//! #30875: the Seed field keeps the values its filter can run.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;
const MEZZOTINT: &str = "filter.pixelate.mezzotint";

fn open(command: &str) -> (App, DialogId) {
    open_with(|app| crate::filter_dialog::open(app, command).unwrap())
}

fn open_with(open_dialog: impl FnOnce(&mut PhotocraftApp) -> DialogId) -> (App, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let id = open_dialog(h.state_mut());
    h.run_steps(4);
    (h, id)
}

fn focus_seed(h: &mut App) {
    h.get_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Seed")).unwrap().click();
    h.run_steps(1);
}

fn seed(h: &App, id: DialogId) -> i64 {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().int("seed").unwrap()
}

fn apply(h: &mut App) {
    let before = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("OK").click();
    h.run_steps(5);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before + 1);
}

#[test]
fn down_stops_at_zero_and_random_gives_a_usable_seed() {
    let (mut h, id) = open(MEZZOTINT);
    focus_seed(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(seed(&h, id), 0);
    h.get_by_label("Random").click();
    h.run_steps(3);
    let drawn = seed(&h, id);
    assert!(u32::try_from(drawn).is_ok());
    apply(&mut h);
}

#[test]
fn typed_and_pasted_seeds_are_kept_in_range_before_ok() {
    for (edit, expected) in [
        (egui::Event::Text("-1".into()), 0),
        (egui::Event::Paste("-2".into()), 0),
        (egui::Event::Text("4294967296".into()), i64::from(u32::MAX)),
        (egui::Event::Text("4294967295".into()), i64::from(u32::MAX)),
    ] {
        let (mut h, id) = open(MEZZOTINT);
        focus_seed(&mut h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.event(edit);
        h.run_steps(1);
        h.key_press(egui::Key::Tab);
        h.run_steps(3);
        if h.query_by_role(Role::AlertDialog).is_some() {
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
        }
        assert_eq!(seed(&h, id), expected);
        apply(&mut h);
    }
}

/// Add Noise and Diffuse store their seed as a signed 32-bit long: a Random seed must still save to an action file.
#[test]
fn random_seeds_of_add_noise_and_diffuse_save_to_an_action_file() {
    for command in crate::filter_dialog::SIGNED_LONG_SEED_FILTERS {
        let (mut h, id) = open(command);
        h.state_mut().run("actions.record", json!({"name": "Noisy"})).unwrap();
        for _ in 0..12 {
            h.get_by_label("Random").click();
            h.run_steps(3);
            assert!(i32::try_from(seed(&h, id)).is_ok(), "{command}");
        }
        apply(&mut h);
        h.state_mut().run("actions.stop", json!({})).unwrap();
        let saved = h.state_mut().run("actions.save", json!({"action": "Noisy"})).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_eq!(saved["skipped"], json!([]), "{command}");
    }
}

/// A script can record an Add Noise or Diffuse seed past the signed 32-bit long: reopening that smart filter keeps it.
#[test]
fn a_recorded_seed_past_the_signed_long_survives_reopening_and_ok() {
    let recorded = i64::from(i32::MAX) + 1;
    for command in crate::filter_dialog::SIGNED_LONG_SEED_FILTERS {
        let (mut h, id) = open_with(|app| {
            crate::filter_dialog::open_smart_edit(app, command, json!({"seed": recorded}).as_object().unwrap(), serde_json::Value::Null).unwrap()
        });
        assert_eq!(seed(&h, id), recorded, "{command}");
        apply(&mut h);
        let (_, params) = h.state().session.journal.last().cloned().unwrap();
        assert_eq!(params["seed"], json!(recorded), "{command}");
    }
    // A new dialog keeps the signed limit.
    let (h, id) = open("filter.noise.addNoise");
    assert!(seed(&h, id) <= i64::from(i32::MAX));
}

/// The same for a recorded action step, played or recorded again: its editor opens on the seed and OK keeps it.
#[test]
fn a_recorded_step_with_a_seed_past_the_signed_long_keeps_it_through_record_again() {
    let recorded = i64::from(i32::MAX) + 1;
    for command in crate::filter_dialog::SIGNED_LONG_SEED_FILTERS {
        let (mut h, id) = open_with(|app| crate::panels::actions::open_recorded_editor(app, command, &json!({"seed": recorded})).unwrap());
        assert_eq!(seed(&h, id), recorded, "{command}");
        apply(&mut h);
        let (_, params) = h.state().session.journal.last().cloned().unwrap();
        assert_eq!(params["seed"], json!(recorded), "{command}");
        // A step within the signed long, and one past the unsigned limit, open as before.
        let (h, id) = open_with(|app| crate::panels::actions::open_recorded_editor(app, command, &json!({"seed": 7})).unwrap());
        assert_eq!(seed(&h, id), 7, "{command}");
        let (h, id) = open_with(|app| crate::panels::actions::open_recorded_editor(app, command, &json!({"seed": i64::from(u32::MAX) + 1})).unwrap());
        assert!(seed(&h, id) <= i64::from(i32::MAX), "{command}");
    }
}

/// Reopening a stored Smart Filter with a seed past the signed long updates that filter: OK runs
/// `layer.smartFilter.setParams` on it, keeps the seed, and adds no second filter.
#[test]
fn ok_on_a_reopened_smart_filter_updates_it_and_keeps_its_seed() {
    let recorded = i64::from(i32::MAX) + 1;
    for command in crate::filter_dialog::SIGNED_LONG_SEED_FILTERS {
        let (mut h, id) = open_with(|app| {
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("edit.fill", json!({"color": "#bf8040"})).unwrap();
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            app.run(command, json!({"seed": recorded})).unwrap();
            let layer = app.session.active().unwrap().active_layer.unwrap();
            let target = crate::smart_filter_dialog::target(app, layer, 0).unwrap();
            assert!(crate::smart_filter_dialog::is_target(&target), "{command}");
            let stored = smart_filters(app, layer);
            assert_eq!(stored.len(), 1, "{command}");
            assert_eq!(stored[0].params["seed"], json!(recorded), "{command}");
            crate::filter_dialog::open_smart_edit(app, command, stored[0].params.as_object().unwrap(), target).unwrap()
        });
        assert_eq!(seed(&h, id), recorded, "{command}");
        apply(&mut h);
        let (journaled, _) = h.state().session.journal.last().cloned().unwrap();
        assert_eq!(journaled, "layer.smartFilter.setParams", "{command}");
        let layer = h.state().session.active().unwrap().active_layer.unwrap();
        let stored = smart_filters(h.state(), layer);
        assert_eq!(stored.len(), 1, "{command}");
        assert_eq!(stored[0].command, command);
        assert_eq!(stored[0].params["seed"], json!(recorded), "{command}");
    }
}

fn smart_filters(app: &PhotocraftApp, layer: photocraft_doc::LayerId) -> Vec<photocraft_doc::SmartFilter> {
    match &app.session.active().unwrap().doc.layer(layer).unwrap().content {
        photocraft_doc::LayerContent::Smart(sm) => sm.smart_filters.clone(),
        _ => panic!("not a Smart Object"),
    }
}

#[test]
fn unsigned_filter_seeds_have_both_limits_and_fibers_keeps_negative_seeds() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for c in photocraft_engine::command_specs().iter().filter(|c| c.id.starts_with("filter.") && c.params.contains(r#""seed":u32="#)) {
        let rows = crate::filter_dialog::params(&mut app, c.id, c.params);
        let row = rows.iter().find(|p| p.key == "seed").unwrap_or_else(|| panic!("{}", c.id));
        // Add Noise and Diffuse save the seed as a signed 32-bit long in an action file.
        let top = if crate::filter_dialog::SIGNED_LONG_SEED_FILTERS.contains(&c.id) { i64::from(i32::MAX) } else { i64::from(u32::MAX) };
        assert!(matches!(row.kind, ParamKind::Int { min: Some(0), max: Some(m), .. } if m == top), "{}", c.id);
    }
    let (mut h, id) = open("filter.render.fibers");
    focus_seed(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(seed(&h, id), -1);
    apply(&mut h);
}
