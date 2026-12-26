use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

const COMMAND: &str = "image.analysis.placeScaleMarker";
type H = Harness<'static, Box<PhotocraftApp>>;

fn open() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1000.0, 700.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(6);
    h
}

fn marker_groups(h: &H) -> usize {
    photocraft_engine::analysis_cmds::scale_marker_groups(&h.state().session.active().unwrap().doc).len()
}

fn length_has_focus(h: &H) -> bool {
    h.query_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Length") && n.is_focused())
}

#[test]
fn length_opens_focused_and_enter_from_it_places_the_marker() {
    let mut h = open();
    assert!(length_has_focus(&h), "the first key goes to Length");
    h.event(egui::Event::Text("7".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!h.state().dialog_open(), "Enter is OK");
    assert_eq!(marker_groups(&h), 1, "OK placed the marker");
}

#[test]
fn escape_closes_the_dialog_without_a_marker() {
    let mut h = open();
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!h.state().dialog_open(), "Escape is Cancel");
    assert_eq!(marker_groups(&h), 0, "Cancel places nothing");
}

fn radio(h: &H, label: &str) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::RadioButton, label).accesskit_node();
    (!node.is_disabled(), node.toggled() == Some(Toggled::True))
}

#[test]
fn text_position_and_color_are_radio_groups_with_the_old_defaults() {
    let h = open();
    assert_eq!(radio(&h, "Bottom"), (true, true));
    assert_eq!(radio(&h, "Top"), (true, false));
    assert_eq!(radio(&h, "Black"), (true, true));
    assert_eq!(radio(&h, "White"), (true, false));
}

#[test]
fn display_text_off_greys_only_the_text_position_group() {
    let mut h = open();
    h.get_by_role_and_label(Role::CheckBox, "Display Text").click();
    h.run_steps(4);
    assert!(!radio(&h, "Bottom").0 && !radio(&h, "Top").0, "Text Position is greyed");
    assert!(radio(&h, "Black").0 && radio(&h, "White").0, "Color stays enabled");
}
