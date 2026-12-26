//! #12558: the Remove tool's options bar has the Generative AI mode button between the brushed-area
//! pair and Sample all layers, labelled with the current mode (Generative AI off by default and after
//! Reset Tool). Its popup lists Mode (Auto, Generative AI on, Generative AI off) and Generative AI
//! processing (Cloud, Device), the processing greyed while the mode is Off. No generative fill is
//! wired, so Auto and On are greyed with the reason, and every mode keeps today's `paint.remove`.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{GenerativeMode, Tool};

const OFF: &str = "Generative AI off";
const ON: &str = "Generative AI on";
const AUTO: &str = "Auto";
const CLOUD: &str = "Cloud";
const DEVICE: &str = "Device";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 60})).unwrap();
    app.ui.tool = Tool::Remove;
    app
}

/// A settled options bar of `app`.
fn bar(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1600.0, 400.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// The node named `label` with `role`.
fn node<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, label: &'a str, role: Role) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label).find(|n| n.accesskit_node().role() == role).unwrap_or_else(|| panic!("no {role:?} named {label:?}"))
}

fn radio<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, label: &'a str) -> egui_kittest::Node<'a> {
    node(h, label, Role::RadioButton)
}

fn disabled(n: &egui_kittest::Node<'_>) -> bool {
    n.accesskit_node().is_disabled()
}

/// The bar with the mode popup opened by a click on the button named `label`.
fn opened(app: Box<PhotocraftApp>, label: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = bar(app);
    node(&h, label, Role::Button).click();
    h.run_steps(4);
    h
}

#[test]
fn auto_on_and_the_processing_are_greyed_while_off() {
    let mut h = opened(app(), OFF);
    for label in [AUTO, ON] {
        let r = radio(&h, label);
        assert!(disabled(&r), "{label} is greyed");
        let why = r.accesskit_node().description().unwrap_or_default().to_owned();
        assert!(why.contains("not available"), "{label} says why it is greyed: {why:?}");
    }
    assert!(!disabled(&radio(&h, OFF)), "Off can be picked");
    assert!(disabled(&radio(&h, CLOUD)) && disabled(&radio(&h, DEVICE)), "Cloud and Device greyed while Off");
    radio(&h, ON).click();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.remove_generative.mode, GenerativeMode::Off, "a greyed choice takes no pick");
}

#[test]
fn processing_is_live_once_the_mode_is_on() {
    // A mode set through the control channel (or a later generative fill) lifts the grey.
    let mut on = app();
    on.ui.tool_options.remove_generative.mode = GenerativeMode::On;
    let h = opened(on, ON);
    assert!(!disabled(&radio(&h, CLOUD)) && !disabled(&radio(&h, DEVICE)), "Cloud and Device live while On");
}

#[test]
fn reset_tool_and_fresh_settings_give_generative_ai_off() {
    assert_eq!(crate::state::ToolOptions::default().remove_generative.mode, GenerativeMode::Off);
    // Settings written before #12558 have no such field and load as Off.
    let mut old = serde_json::to_value(crate::state::ToolOptions::default()).unwrap();
    old.as_object_mut().unwrap().remove("remove_generative");
    let loaded: crate::state::ToolOptions = serde_json::from_value(old).unwrap();
    assert_eq!(loaded.remove_generative.mode, GenerativeMode::Off);
    let mut app = app();
    app.ui.tool_options.remove_generative.mode = GenerativeMode::Auto;
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "tool.reset", json!({})).unwrap();
    assert_eq!(app.ui.tool_options.remove_generative.mode, GenerativeMode::Off, "Reset Tool restores Off");
}

/// Whatever the mode holds, `paint.remove` gets today's params.
#[test]
fn every_mode_keeps_todays_remove_params() {
    let mut o = crate::state::ToolOptions::default();
    let off = super::remove_params(&o, true, false);
    assert_eq!(off, json!({"sampleAllLayers": false, "newLayer": false}));
    for mode in [GenerativeMode::Auto, GenerativeMode::On] {
        o.remove_generative.mode = mode;
        assert_eq!(super::remove_params(&o, true, false), off, "{mode:?} sends the params Off sends");
    }
}
