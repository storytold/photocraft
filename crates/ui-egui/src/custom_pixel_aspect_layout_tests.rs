//! View › Pixel Aspect Ratio › Custom Pixel Aspect Ratio…: the Save Pixel Aspect Ratio dialog's buttons and Tab order.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The focused control's label, without a caption's colon.
fn focused(h: &H) -> String {
    let label = h.query_by(|node| node.is_focused()).and_then(|node| node.accesskit_node().label()).unwrap_or_default();
    label.trim_end_matches(':').to_owned()
}

fn tab(h: &mut H) -> String {
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    focused(h)
}

#[test]
fn buttons_stand_beside_the_fields_and_tab_goes_from_factor_to_ok() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let mut h: H = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, "view.pixelAspectRatio.custom", json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);

    let name = h.query_all_by_role(Role::TextInput).next().expect("the Name field").rect();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    assert!(ok.left() >= name.right(), "OK is right of Name: {ok:?} {name:?}");
    assert!(cancel.top() >= ok.bottom(), "Cancel is below OK: {cancel:?} {ok:?}");
    assert!(h.query_all_by_role(Role::Slider).next().is_none(), "Factor has no slider");

    assert_eq!(focused(&h), "Name");
    assert_eq!(tab(&mut h), "Factor");
    // Tabbing in selects the value, so typing replaces it.
    h.event(egui::Event::Text("2".into()));
    h.run_steps(3);
    assert_eq!(tab(&mut h), "OK");
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog).unwrap();
    let fields: Value = serde_json::to_value(form.fields()).unwrap();
    assert_eq!(fields["ratio"].as_f64(), Some(2.0));
    assert_eq!(tab(&mut h), "Cancel");
}
