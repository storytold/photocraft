//! #25074: the Brush Preset picker opened from the options bar's chip is about 280 x 360 and centred under the chip.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::Panel::top(egui::IdSalt::new("options")).show(ui, |ui| crate::panels::options_bar::options_bar(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(12);
    h
}

fn chip(h: &Harness<'static, Box<PhotocraftApp>>) -> Rect {
    h.get_all_by_role(Role::ComboBox).next().expect("the picker chip").rect()
}

fn popover(h: &Harness<'static, Box<PhotocraftApp>>) -> Rect {
    h.get_all_by_role(Role::Dialog).next().expect("the picker popover").rect()
}

#[test]
fn the_chip_picker_opens_centred_under_the_chip_at_a_default_size() {
    let mut h = harness();
    let chip = chip(&h);
    h.get_all_by_role(Role::ComboBox).next().unwrap().click();
    h.run_steps(12);
    let pop = popover(&h);
    assert!((pop.center().x - chip.center().x).abs() < 2.0, "centred on the chip: {pop:?} under {chip:?}");
    assert!(pop.min.y >= chip.max.y - 1.0, "it hangs below the chip: {pop:?} under {chip:?}");
    assert!(pop.height() < 420.0, "about 360 high, not down to the window's bottom: {pop:?}");
    assert!(pop.width() < 340.0, "about 280 wide, not the 378 of before: {pop:?}");
}
