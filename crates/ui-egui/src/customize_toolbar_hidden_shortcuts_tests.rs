//! #12594: the Customize Toolbar dialog's Disable Shortcuts for Hidden Toolbar Extras checkbox.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{CustomizeToolbarDialog, open};
use crate::PhotocraftApp;

const BOX: &str = "Disable Shortcuts for Hidden Toolbar Extras";
const MORE: &str = "Toggle showing extra tools in the last toolbar slot";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let id = open(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    (h, id)
}

/// Whether the checkbox shows checked, and whether it is enabled.
fn shown(h: &H) -> (bool, bool) {
    let node = h.get_by_role_and_label(Role::CheckBox, BOX);
    (node.accesskit_node().toggled() == Some(Toggled::True), !node.accesskit_node().is_disabled())
}

fn click(h: &mut H, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).click();
    h.run_steps(4);
}

fn finish(h: &mut H, id: DialogId, done: bool) {
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    if done {
        crate::dialogs::confirm(app, &ctx, id).unwrap()
    } else {
        crate::dialogs::cancel(app, &ctx, id).unwrap()
    }
    h.run_steps(2);
}

fn stored(h: &H) -> bool {
    h.state().session.prefs().toolbar.disable_hidden_shortcuts
}

fn reopen(h: &mut H) -> DialogId {
    let id = open(h.state_mut());
    h.run_steps(4);
    id
}

#[test]
fn done_stores_the_checkbox_cancel_drops_it_and_restore_defaults_clears_it() {
    let (mut h, id) = harness();
    assert_eq!(shown(&h), (false, true), "off by default");
    click(&mut h, Role::CheckBox, BOX);
    finish(&mut h, id, false);
    assert!(!stored(&h), "Cancel dropped it");
    let id = reopen(&mut h);
    click(&mut h, Role::CheckBox, BOX);
    finish(&mut h, id, true);
    assert!(stored(&h), "Done stored it");
    let id = reopen(&mut h);
    assert_eq!(shown(&h), (true, true), "it opens as stored");
    click(&mut h, Role::Button, "Restore Defaults");
    assert_eq!(shown(&h), (false, true));
    finish(&mut h, id, true);
    assert!(!stored(&h));
}

#[test]
fn without_the_extras_slot_the_checkbox_is_held_on() {
    let (mut h, id) = harness();
    click(&mut h, Role::Button, MORE);
    assert_eq!(shown(&h), (true, false), "checked and disabled");
    let ctx = h.ctx.clone();
    let refused = h.state_mut().framework.dialogs.set_json_field(&ctx, id, "disableHiddenShortcuts", json!(false));
    assert!(refused.is_err(), "the control channel says why it can't be turned off");
    click(&mut h, Role::Button, MORE);
    assert_eq!(shown(&h), (false, true), "its own value is back");
    click(&mut h, Role::Button, MORE);
    finish(&mut h, id, true);
    assert!(stored(&h), "Done stored it as it showed");
    assert!(h.state().framework.dialogs.get_by_id::<CustomizeToolbarDialog>(id).is_none());
}
