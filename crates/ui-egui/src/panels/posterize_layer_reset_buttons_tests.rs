//! View previous state and Reset in a Posterize layer's Properties are greyed again after Reset (#25889).

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{Adjustment, LayerContent};
use serde_json::json;

use crate::PhotocraftApp;

/// The Properties panel of a Posterize layer: a new one picked in the Adjustments panel, or one that already has
/// `opening` levels.
fn harness(opening: Option<u32>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    session.execute("edit.fill", json!({"color": "#b04020"})).unwrap();
    if let Some(levels) = opening {
        session.execute("layer.newAdjustmentLayer.posterize", json!({})).unwrap();
        let id = session.active().unwrap().active_layer.unwrap();
        session.execute("layer.setAdjustment", json!({"layer": id.0, "levels": levels})).unwrap();
    }
    let app = PhotocraftApp::new(session, Default::default());
    let mut properties = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(320.0, 900.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            app.frame += 1;
            properties |= app
                .session
                .active()
                .and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id)))
                .is_some_and(|l| matches!(l.content, LayerContent::Adjustment(_)));
            crate::i18n::with_language(crate::i18n::Lang::EN, || {
                if properties {
                    crate::panels::properties::panel(app, ui);
                } else {
                    crate::panels::properties::adjustments::panel(app, ui);
                }
            });
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    if opening.is_none() {
        h.get_by_label("Posterize").click();
        h.run_steps(4);
    }
    h
}

fn disabled(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled()
}

/// Both buttons are greyed when the panel opens, live after a change, greyed after Reset, and live again after the next
/// change. View previous state keeps the opening settings, also when they are not the defaults.
#[test]
fn reset_greys_previous_state_and_reset_again() {
    for opening in [None, Some(8)] {
        let mut h = harness(opening);
        let id = h.state().session.active().unwrap().active_layer.unwrap();
        let original = h.state().adjust_previous.as_ref().unwrap().found.clone();
        assert_eq!(original, Adjustment::Posterize { levels: opening.unwrap_or(4) });
        assert!(disabled(&h, "View previous state") && disabled(&h, "Reset to defaults"), "greyed when opened");

        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "levels": 6})).unwrap();
        h.run_steps(4);
        assert!(!disabled(&h, "View previous state") && !disabled(&h, "Reset to defaults"), "live after a change");

        h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
        h.run_steps(4);
        let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
        let LayerContent::Adjustment(Adjustment::Posterize { levels }) = &layer.content else { panic!("expected a Posterize layer") };
        assert_eq!(*levels, 4, "Reset gives the default levels");
        assert!(disabled(&h, "View previous state") && disabled(&h, "Reset to defaults"), "greyed after Reset");
        assert_eq!(h.state().adjust_previous.as_ref().unwrap().found, original, "View previous state keeps the opening settings");

        // Even a return to the nondefault levels the panel first showed is a new change.
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "levels": opening.unwrap_or(6)})).unwrap();
        h.run_steps(4);
        assert!(!disabled(&h, "View previous state") && !disabled(&h, "Reset to defaults"), "live after the next change");
    }
}

/// Reset Posterize in the Properties menu leaves the footer as the footer's own Reset does: both buttons greyed, the
/// opening settings kept, and the next change lights them again.
#[test]
fn the_menu_reset_greys_previous_state_and_reset() {
    let mut h = harness(Some(8));
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "levels": 6})).unwrap();
    h.run_steps(4);
    assert!(!disabled(&h, "View previous state") && !disabled(&h, "Reset to defaults"), "live after a change");

    let ctx = h.ctx.clone();
    let reset = craft::ui::runtime::commands::CommandRef::from(crate::panels::properties::adjustments::PropertiesCommand::ResetPosterize);
    assert!(crate::panels::registry::run_fired(h.state_mut(), &ctx, &reset));
    h.run_steps(4);
    assert!(disabled(&h, "View previous state") && disabled(&h, "Reset to defaults"), "greyed after the menu's Reset");
    assert_eq!(h.state().adjust_previous.as_ref().unwrap().found, Adjustment::Posterize { levels: 8 }, "the opening settings are kept");

    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "levels": 8})).unwrap();
    h.run_steps(4);
    assert!(!disabled(&h, "View previous state") && !disabled(&h, "Reset to defaults"), "live after the next change");
}
