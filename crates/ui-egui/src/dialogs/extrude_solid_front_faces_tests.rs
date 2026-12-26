//! #29814: Solid Front Faces is greyed in the Extrude dialog while Pyramids is chosen.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const ID: &str = "filter.stylize.extrude";

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app with a small grey picture and its dialogs on screen.
fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), ID).expect("the dialog opens");
    h.run_steps(4);
    id
}

/// Sets a value as `ui.dialog.set` does; false when the dialog refuses it.
fn set(h: &mut App, id: DialogId, key: &str, value: Value) -> bool {
    let ctx = h.ctx.clone();
    let took = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).is_ok();
    h.run_steps(2);
    took
}

fn press(h: &mut App, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(6);
}

/// Whether the checkbox takes input, and whether it is ticked.
fn state(h: &App, name: &str) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, name);
    let node = node.accesskit_node();
    (!node.is_disabled(), node.toggled() == Some(egui::accesskit::Toggled::True))
}

const SOLID: &str = "Solid Front Faces";

#[test]
fn pyramids_grey_it_and_blocks_bring_it_back_as_it_was() {
    for ticked in [false, true] {
        let mut h = app();
        let id = open(&mut h);
        assert_eq!(state(&h, SOLID), (true, false), "Blocks at the first opening");
        assert!(set(&mut h, id, "solidFrontFaces", json!(ticked)));
        assert!(set(&mut h, id, "type", json!("pyramids")));
        assert_eq!(state(&h, SOLID), (false, ticked));
        assert!(!set(&mut h, id, "solidFrontFaces", json!(!ticked)), "the greyed row takes nothing");
        assert!(state(&h, "Mask Incomplete Blocks").0, "the other checkbox stays live");
        // OK keeps the check mark for the next opening with Blocks.
        press(&mut h, "OK");
        let id = open(&mut h);
        assert_eq!(state(&h, SOLID), (false, ticked), "opened with the remembered Pyramids");
        assert!(set(&mut h, id, "type", json!("blocks")));
        assert_eq!(state(&h, SOLID), (true, ticked));
    }
}

#[test]
fn a_recorded_step_with_blocks_keeps_it_after_pyramids() {
    for recorded in [false, true] {
        let mut h = app();
        let id = open(&mut h);
        assert!(set(&mut h, id, "solidFrontFaces", json!(!recorded)) && set(&mut h, id, "type", json!("pyramids")));
        press(&mut h, "OK");
        let step = json!({"type": "blocks", "size": 20, "solidFrontFaces": recorded});
        crate::panels::actions::open_recorded_editor(h.state_mut(), ID, &step).expect("the step's dialog opens");
        h.run_steps(4);
        assert_eq!(state(&h, SOLID), (true, recorded));
    }
}

#[test]
fn the_command_still_takes_both() {
    let mut pictures = Vec::new();
    for solid in [false, true] {
        let mut h = app();
        let app = h.state_mut();
        app.run("filter.noise.addNoise", json!({"amount": 80, "seed": 3})).unwrap();
        app.run(ID, json!({"type": "pyramids", "size": 10, "solidFrontFaces": solid})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        pictures.push(photocraft_compose::render(doc, doc.bounds()).into_px());
    }
    assert!(pictures[0] == pictures[1]);
}
