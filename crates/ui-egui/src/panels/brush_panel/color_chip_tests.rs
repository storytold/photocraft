//! #28238: a preset made with Include Color ends its row with a chip of its stored colour, named in the row's
//! accessible description; a preset without one has no chip.

use crate::app::framework::BuildApp;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;

#[test]
fn a_preset_with_a_stored_colour_shows_and_reads_its_chip() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    *app.session.tools.presets = Arc::new(Vec::new());
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    app.run("brush.presets.save", json!({"name": "Inked", "color": true})).unwrap();
    app.run("brush.presets.save", json!({"name": "Plain"})).unwrap();
    // The chip keeps the stored colour, not the current one.
    app.session.tools.foreground = [0.0, 0.0, 1.0, 1.0];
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
    let described = |name: &str| {
        let row = h.get_all_by_label_contains(name).find(|n| n.accesskit_node().is_selectable()).unwrap_or_else(|| panic!("the row of {name}"));
        row.accesskit_node().description().unwrap_or_default()
    };
    assert!(described("Inked").contains("#ff0000"), "{}", described("Inked"));
    assert!(!described("Plain").contains('#'), "{}", described("Plain"));
}
