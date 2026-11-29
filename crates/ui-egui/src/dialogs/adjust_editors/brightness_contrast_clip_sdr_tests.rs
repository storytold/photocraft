//! Clip to SDR in the Brightness/Contrast dialog (#14357): shown, ticked, only for 32-bit documents, and never part of
//! the command's params.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::adjust_dialog::{hosted, open};

const COMMAND: &str = "image.adjustments.brightnessContrast";

/// The Brightness/Contrast dialog over a new document `depth` bits per channel.
fn dialog_at(depth: u32) -> (Harness<'static, Box<PhotocraftApp>>, craft::ui::dialog::DialogId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth})).unwrap();
    let app = PhotocraftApp::new(s, crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    (h, id)
}

/// Whether the dialog shows Clip to SDR, and ticked.
fn clip_box(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<bool> {
    let node = h.query_all_by_role(Role::CheckBox).find(|node| node.accesskit_node().label().as_deref() == Some("Clip to SDR"))?;
    Some(node.accesskit_node().toggled() == Some(Toggled::True))
}

#[test]
fn only_a_32_bit_document_shows_clip_to_sdr_ticked() {
    for depth in [8, 16] {
        let (h, _) = dialog_at(depth);
        assert_eq!(clip_box(&h), None, "a {depth}-bit document has no Clip to SDR");
    }
    let (h, _) = dialog_at(32);
    assert_eq!(clip_box(&h), Some(true), "a 32-bit document shows Clip to SDR, ticked");
}

#[test]
fn unticking_clip_to_sdr_leaves_the_params_as_they_were() {
    let (mut h, id) = dialog_at(32);
    let before = hosted(h.state(), id).map(|dialog| dialog.value().params(true));
    let check = h.query_all_by_role(Role::CheckBox).find(|node| node.accesskit_node().label().as_deref() == Some("Clip to SDR"));
    check.expect("the Clip to SDR check box").click();
    h.run_steps(3);
    assert_eq!(clip_box(&h), Some(false), "the click unticks it");
    assert_eq!(hosted(h.state(), id).map(|dialog| dialog.value().params(true)), before, "no param follows the check box");
}
