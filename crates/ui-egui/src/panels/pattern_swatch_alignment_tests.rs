//! Options-bar pattern swatches share their neighbours' vertical centre (#31101).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

#[test]
fn pattern_swatches_line_up_even_when_disabled() {
    for (tool, neighbour) in [(Tool::PaintBucket, "Source"), (Tool::Patch, "Use Pattern"), (Tool::Healing, "Aligned"), (Tool::PatternStamp, "Aligned")] {
        for enabled in [false, true] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            app.run("file.new", json!({"width":40,"height":40})).unwrap();
            app.ui.tool = tool;
            if enabled {
                app.ui.tool_options.bucket_fill_pattern = true;
                app.ui.tool_options.healing_source = "pattern".into();
                app.run("select.all", json!({})).unwrap();
            }
            crate::theme::install_fonts(app.ctx());
            crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
            let mut h = egui_kittest::Harness::builder()
                .with_context(app.ctx().clone())
                .with_size(egui::vec2(2400.0, 300.0))
                .with_step_dt(1.0 / 60.0)
                .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
            h.run_steps(4);
            let control = |name: &str| h.query_all_by_label(name).find(|n| n.accesskit_node().role() != Role::Label).unwrap().rect();
            let y = control("Patterns").center().y;
            let reference = control(neighbour).center().y;
            assert!((y - reference).abs() <= 1.0, "{tool:?}, enabled {enabled}: {y} vs {reference}");
        }
    }
}
