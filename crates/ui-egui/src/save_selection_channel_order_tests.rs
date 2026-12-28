//! #31821: Select › Save Selection lists the alpha channels first, in Channels panel order, and New last. New is
//! still the entry the dialog opens on, and the value it sends stays `new`.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const SAVE: &str = "select.saveSelection";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with a selection and the given alpha channels saved in that order.
fn harness(alphas: &[&str]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 10, "height": 10})).unwrap();
    for name in alphas {
        app.run(SAVE, json!({"name": name})).unwrap();
    }
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, SAVE, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let dialog = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    h.run_steps(4);
    dialog
}

fn field(h: &H, dialog: DialogId, key: &str) -> Option<Value> {
    let form = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(dialog)?;
    serde_json::to_value(form.fields()).ok()?.get(key).cloned()
}

/// Opens the Channel dropdown and returns its entries from top to bottom.
fn channel_list(h: &mut H) -> Vec<String> {
    let combo = h
        .query_all_by_role(Role::ComboBox)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Channel"))
        .expect("a Channel dropdown");
    combo.click();
    h.run_steps(3);
    let mut entries: Vec<(f32, String)> =
        h.query_all_by_role(Role::ListBoxOption).filter_map(|n| Some((n.rect().min.y, n.accesskit_node().label()?.to_string()))).collect();
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    entries.into_iter().map(|(_, label)| label).collect()
}

#[test]
fn the_alpha_channels_come_first_in_panel_order_and_new_last() {
    let mut h = harness(&["Keep", "Edges", "Sky"]);
    let dialog = open(&mut h);
    assert_eq!(field(&h, dialog, "channel"), Some(json!("new")), "New is preselected");
    assert_eq!(channel_list(&mut h), ["Keep", "Edges", "Sky", "New"], "top to bottom");
}

#[test]
fn without_alpha_channels_new_is_the_only_entry_and_preselected() {
    let mut h = harness(&[]);
    let dialog = open(&mut h);
    assert_eq!(field(&h, dialog, "channel"), Some(json!("new")));
    assert_eq!(channel_list(&mut h), ["New"]);
}

#[test]
fn ok_on_new_still_adds_a_channel_after_the_others() {
    let mut h = harness(&["Sky"]);
    let dialog = open(&mut h);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "name", json!("Keep")).unwrap();
    h.run_steps(2);
    assert_eq!(field(&h, dialog, "channel"), Some(json!("new")), "the value for New stays `new`");
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(3);
    let names: Vec<String> = h.state().session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["Sky", "Keep"]);
}
