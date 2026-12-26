//! #32036: the Reduce Noise field of Smart Sharpen shows its percent sign and reads a number with or without it.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "filter.sharpen.smartSharpen";

type App = Harness<'static, Box<PhotocraftApp>>;

fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn field<'a>(h: &'a App, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::SpinButton, name)
}

fn shown(h: &App, name: &str) -> String {
    field(h, name).accesskit_node().value().unwrap_or_default()
}

fn type_noise(h: &mut App, text: &str) {
    field(h, "Reduce Noise").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn sent(h: &App, id: DialogId) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(COMMAND, dialog.fields())
}

#[test]
fn reduce_noise_shows_a_percent_sign_and_keeps_its_value() {
    let layer = format!("{}sharpen.smartSharpen", photocraft_engine::filter_layer::NEW_PREFIX);
    for command in [COMMAND, layer.as_str()] {
        let mut h = app();
        let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
        h.run_steps(4);
        assert!(shown(&h, "Amount").ends_with('%'), "{command}: {}", shown(&h, "Amount"));
        assert_eq!(shown(&h, "Reduce Noise").replace(' ', ""), "10%", "{command}");
        for text in ["25", "25%", "25 %"] {
            type_noise(&mut h, "40");
            type_noise(&mut h, text);
            assert_eq!(shown(&h, "Reduce Noise").replace(' ', ""), "25%", "{command}: typed {text}");
            assert_eq!(sent(&h, id)["reduceNoise"].as_f64(), Some(25.0), "{command}: the command gets the bare number");
        }
        assert!(!shown(&h, "Radius").contains('%'), "{command}: Radius keeps its own unit");
    }
}
