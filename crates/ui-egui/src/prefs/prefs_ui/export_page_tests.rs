//! #13783: Preferences › Export in titled groups (Quick Export Format, Location, Metadata, Color
//! Space), the reference labels (PNG, "Convert to sRGB"), the location as two radio buttons and no
//! editable last-folder field.
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;
const ASK: &str = "Ask where to export each time";
const ASSETS: &str = "Export files to an assets folder next to the current document";

fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        crate::prefs_ui::open_preferences(&mut app, "export");
        app
    });
    h.run_steps(5);
    h
}

/// Where the group titled `label` starts: its heading (the group around it carries the same name).
fn y(h: &H, label: &str) -> f32 {
    h.get_by_role_and_label(Role::Heading, label).rect().min.y
}

fn selected(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn the_page_has_the_quick_export_groups_in_order() {
    let h = harness();
    let order = ["Quick Export Format", "Quick Export Location", "Quick Export Metadata", "Quick Export Color Space"].map(|g| y(&h, g));
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert!(h.query_by_role_and_label(Role::CheckBox, "Convert to sRGB").is_some());
    assert!(h.query_by_label("Last Folder").is_none() && h.query_by_label("Last folder").is_none());
}

#[test]
fn the_location_is_two_radio_buttons() {
    let mut h = harness();
    assert!(selected(&h, ASK) && !selected(&h, ASSETS));
    h.get_by_role_and_label(Role::RadioButton, ASSETS).click();
    h.run_steps(4);
    assert!(selected(&h, ASSETS) && !selected(&h, ASK), "clicking the label selects it");
}
