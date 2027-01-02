//! The colour setting does not apply to a grayscale image (#31748).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn only_the_colour_control_is_blank_and_disabled_in_gray() {
    for mode in ["gray", "rgb", "lab", "cmyk"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":32, "height":32, "mode":mode})).unwrap();
        crate::filter_dialog::open(&mut app, "filter.noise.reduceNoise").unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(1200.0, 900.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        for role in [Role::SpinButton, Role::Slider] {
            let colour = h.get_by_role_and_label(role, "Reduce Color Noise");
            assert_eq!(colour.accesskit_node().is_disabled(), mode == "gray", "{mode}");
            if mode == "gray" && role == Role::SpinButton {
                assert!(colour.accesskit_node().value().unwrap_or_default().is_empty());
            }
            assert!(!h.get_by_role_and_label(role, "Strength").accesskit_node().is_disabled());
        }
    }
}

const REDUCE_NOISE: &str = "filter.noise.reduceNoise";

type Host = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn host() -> Host {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

/// Opens Reduce Noise on a new document of `mode`; with `edits`, sets them and presses OK.
fn open(h: &mut Host, mode: &str, edits: Option<&[(&str, i32)]>) -> craft::ui::dialog::DialogId {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    let ctx = h.ctx.clone();
    h.state_mut().run("file.new", json!({"width":32, "height":32, "mode":mode, "background":"#808080"})).unwrap();
    let id = crate::filter_dialog::open(h.state_mut(), REDUCE_NOISE).unwrap();
    h.run_steps(4);
    if let Some(edits) = edits {
        for (key, value) in edits {
            h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
        }
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(5);
        assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
    }
    id
}

/// The last Reduce Noise run's parameters.
fn last_run(h: &Host) -> serde_json::Value {
    h.state().session.journal.iter().rfind(|(command, _)| command == REDUCE_NOISE).map(|(_, params)| params.clone()).expect("Reduce Noise ran")
}

#[test]
fn grayscale_ok_keeps_the_last_colour_amount_and_remembers_strength() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;

    let mut h = host();
    open(&mut h, "rgb", Some(&[("reduceColorNoise", 73)]));
    open(&mut h, "gray", Some(&[("strength", 8)]));
    let id = open(&mut h, "rgb", None);
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    assert_eq!(dialog.fields().number("reduceColorNoise"), Some(73.0));
    assert_eq!(dialog.fields().number("strength"), Some(8.0));
}

/// The blank Grayscale row holds the colour document's last confirmed amount, so OK runs it and Last Filter repeats it on a
/// colour image; with none confirmed it holds the command's default.
#[test]
fn grayscale_ok_runs_the_saved_colour_amount_and_last_filter_repeats_it() {
    let mut h = host();
    open(&mut h, "gray", Some(&[("strength", 3)]));
    let default = last_run(&h)["reduceColorNoise"].as_f64().expect("the run carries the amount");
    assert_ne!(default, 73.0);

    open(&mut h, "rgb", Some(&[("reduceColorNoise", 73)]));
    open(&mut h, "gray", Some(&[("strength", 8)]));
    let run = last_run(&h);
    assert_eq!(run["strength"].as_f64(), Some(8.0));
    assert_eq!(run["reduceColorNoise"].as_f64(), Some(73.0), "OK in Grayscale ran the saved amount: {run}");

    h.state_mut().run("file.new", json!({"width":32, "height":32, "mode":"rgb", "background":"#808080"})).unwrap();
    h.state_mut().run("filter.lastFilter", json!({})).unwrap();
    let repeated = last_run(&h);
    assert_eq!(repeated["reduceColorNoise"].as_f64(), Some(73.0), "Last Filter on RGB repeats the amount: {repeated}");
    assert_eq!(repeated["strength"].as_f64(), Some(8.0));
}
