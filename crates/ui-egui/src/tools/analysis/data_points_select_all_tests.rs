use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::app::framework::BuildApp;
use crate::{PhotocraftApp, Services};

const COMMAND: &str = "image.analysis.selectDataPoints";
const SELECT: &str = "Select All";
const DESELECT: &str = "Deselect All";
type H = Harness<'static, Box<PhotocraftApp>>;

fn open(points: Value) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run(COMMAND, points).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 800.0)).build_app(|ui, app| crate::dialogs::run(app, ui), app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(6);
    h
}

fn enabled(h: &H, label: &str) -> bool {
    !h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

fn click(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(4);
}

fn checkboxes(h: &H) -> (usize, usize) {
    let boxes: Vec<_> = h.query_all_by_role(Role::CheckBox).map(|n| n.accesskit_node().toggled()).collect();
    (boxes.len(), boxes.iter().filter(|state| **state == Some(Toggled::True)).count())
}

fn selected(h: &mut H) -> Value {
    h.state_mut().session.execute(COMMAND, json!({})).unwrap()["dataPoints"].clone()
}

#[test]
fn data_points_bulk_buttons_track_all_none_and_partial_states() {
    let mut h = open(json!({}));
    let defaults = selected(&mut h);
    assert!(!enabled(&h, SELECT));
    assert!(enabled(&h, DESELECT));
    let select = h.get_by_role_and_label(Role::Button, SELECT).rect();
    let deselect = h.get_by_role_and_label(Role::Button, DESELECT).rect();
    assert!(select.right() <= deselect.left(), "Select All is to the left");

    let (total, checked) = checkboxes(&h);
    assert!(total > 0);
    assert_eq!(checked, total);

    click(&mut h, DESELECT);
    assert_eq!(checkboxes(&h), (total, 0));
    assert!(enabled(&h, SELECT));
    assert!(!enabled(&h, DESELECT));
    assert!(!enabled(&h, "OK"), "an empty set is still refused");
    click(&mut h, "Cancel");
    assert_eq!(selected(&mut h), defaults);

    let mut h = open(json!({"selection": ["area"], "ruler": [], "count": []}));
    let partial = selected(&mut h);
    assert!(enabled(&h, SELECT) && enabled(&h, DESELECT));
    click(&mut h, SELECT);
    assert_eq!(checkboxes(&h), (total, total));
    assert!(!enabled(&h, SELECT));
    assert!(enabled(&h, DESELECT) && enabled(&h, "OK"));
    assert_eq!(selected(&mut h), partial, "the dialog stores changes on OK");
    click(&mut h, "OK");
    assert!(!h.state().dialog_open());
    assert_eq!(selected(&mut h), defaults);
}
