//! #25976: Preferences › Plugins shows Enable Generator in a titled Generator group with its tooltip text, and the
//! two plug-in folder rows in a group after it.
use craft::ui::patterns::preferences::{PreferencesModel, SettingsDocument};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs;

use super::{PrefPages, rules};
use crate::PhotocraftApp;

#[test]
fn enable_generator_has_its_tooltip_text() {
    let doc = SettingsDocument::new(PrefPages::of(&prefs::Preferences::default())).expect("the pages serialize").rules(rules(&egui::Context::default()));
    let pages = PreferencesModel::pages(&doc);
    let row = pages
        .iter()
        .flat_map(|page| page.groups.iter().flat_map(|group| group.rows.iter()))
        .find(|row| row.key == "plugIns.generatorEnabled")
        .expect("the Enable Generator row");
    // The window shows a rule's help as the row's hover text.
    assert_eq!(row.tooltip, Some("Enable Generator Plug-Ins."));
}

#[test]
fn the_plugins_page_has_the_generator_group_before_the_folder_group() {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        crate::prefs_ui::open_preferences(&mut app, "plugIns");
        app
    });
    h.run_steps(5);
    let generator = h.get_by_role_and_label(Role::Heading, "Generator").rect().min.y;
    let folders = h.get_by_role_and_label(Role::Heading, "Additional Plug-ins").rect().min.y;
    assert!(generator < folders, "Generator at {generator}, folders at {folders}");
    assert!(h.query_by_role_and_label(Role::CheckBox, "Enable Generator").is_some());
}
