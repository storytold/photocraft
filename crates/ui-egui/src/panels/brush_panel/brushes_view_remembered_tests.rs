//! The Brushes panel's open and closed groups outlive a restart (#23603): a group the user opened or closed comes back
//! that way in the next launch, which reads the same preferences.

use crate::app::framework::BuildApp;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

fn kit(name: &str, group: &str) -> paint::BrushPreset {
    paint::BrushPreset { name: name.into(), brush: Default::default(), builtin: false, group: group.into(), folder: Vec::new(), captures: Default::default() }
}

/// The Brushes panel of an app launched with `prefs`, over General Brushes (Soft Round) and the user's Inks (Pen).
fn launch(prefs: Option<photocraft_engine::prefs::Preferences>) -> H {
    let mut session = photocraft_engine::Session::new();
    if let Some(prefs) = prefs {
        session.prefs.edit(|p| *p = prefs);
    }
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    *app.session.tools.presets = std::sync::Arc::new(vec![kit("Soft Round", "General Brushes"), kit("Pen", "Inks")]);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(400.0, 700.0)).with_step_dt(1.0 / 60.0).build_app(
        move |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            (crate::panels::registry::entry("brushes").expect("the Brushes panel").body)(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

/// Whether a row whose label starts with `name` is shown.
fn shown(h: &H, name: &str) -> bool {
    h.query_all(egui_kittest::kittest::by()).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(name)))
}

/// Clicks a group header's disclosure button, labelled "Expand <group>" or "Collapse <group>".
fn click_disclosure(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

#[test]
fn groups_opened_and_closed_come_back_after_a_restart() {
    let mut h = launch(None);
    assert!(!shown(&h, "Soft Round") && shown(&h, "Pen"), "a built-in group starts closed and the user's own starts open");
    click_disclosure(&mut h, "Expand General Brushes");
    click_disclosure(&mut h, "Collapse Inks");
    assert!(shown(&h, "Soft Round") && !shown(&h, "Pen"), "the clicks flipped both groups");

    let saved = h.state().session.prefs().clone();
    let again = launch(Some(saved));
    assert!(shown(&again, "Soft Round"), "the opened built-in group is still open after the restart");
    assert!(!shown(&again, "Pen"), "the closed group of the user's own is still closed after the restart");

    // The second launch moved the dialogs' memories out of the preferences; with no view change since, a third launch
    // still finds the remembered view there.
    let saved = again.state().session.prefs().clone();
    let third = launch(Some(saved));
    assert!(shown(&third, "Soft Round") && !shown(&third, "Pen"), "the groups keep their state through a launch with no view change");
}
