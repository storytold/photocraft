//! Panels and controls that replay a memoized view must follow state no command changes: the toolbar chips' channel
//! target, the options bar's panel toggles, the Layers panel's font scan and its rollover on the canvas.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::region_versions;
use crate::PhotocraftApp;
use crate::state::Tool;

/// A document with a second layer in the real window, the Move tool active.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        app
    });
    h.run_steps(8);
    h
}

/// Targeting a colour channel turns the toolbar's chips grey, which runs no command: the footer's version moves.
#[test]
fn a_targeted_channel_moves_the_toolbar_footer_version() {
    let mut h = harness();
    let before = region_versions::toolbar_footer(h.state());
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    assert_ne!(region_versions::toolbar_footer(h.state()), before, "the chips are redrawn in grey");
}

/// Closing Brush Settings by its tab, and the tool preset picker opening, are no input to the options bar.
#[test]
fn panel_toggles_and_the_preset_picker_move_the_options_bar_version() {
    let mut h = harness();
    let app = h.state_mut();
    super::panel_docking::show_panel(app, "brushSettings", Some(true)).unwrap();
    let open = region_versions::options_bar(app);
    super::panel_docking::show_panel(app, "brushSettings", None).unwrap();
    assert!(!super::panel_docking::is_shown(app, "brushSettings"), "the tab's toggle closes Brush Settings");
    assert_ne!(region_versions::options_bar(app), open, "the Brush Settings button is released");
    let closed = region_versions::options_bar(app);
    app.ui.tool_preset_picker = true;
    assert_ne!(region_versions::options_bar(app), closed, "the picker opens");
}

/// A family served after launch ends the font scan's wait: the Layers panel runs again to show its missing-font badges.
#[test]
fn a_font_scan_result_moves_the_layers_version() {
    let h = harness();
    let before = region_versions::panel(h.state(), "layers");
    let _catalog = crate::served_fonts::changing_catalog();
    photocraft_text::served::add_families(["Stale Panel Keys Test Family".to_owned()]);
    assert_ne!(region_versions::panel(h.state(), "layers"), before);
}

/// The centre of the Background's row in the Layers panel (the name also labels other controls).
fn background_row(h: &Harness<'static, Box<PhotocraftApp>>) -> egui::Pos2 {
    let row = h
        .query_all_by_label("Background")
        .find(|n| matches!(n.accesskit_node().role(), Role::Row | Role::ListItem | Role::TreeItem | Role::ListBoxOption))
        .expect("a Layers row named Background");
    let b = row.accesskit_node().bounding_box().expect("a laid out row");
    egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// A layer hovered in the Layers panel stays outlined on the canvas while the pointer rests or moves within its row,
/// where the memoized panel does not run, and ends when the pointer leaves the panel.
#[test]
fn the_layers_rollover_lasts_while_the_pointer_stays_on_the_row() {
    let mut h = harness();
    let row = background_row(&h);
    h.hover_at(row);
    h.run_steps(4);
    let hovered = h.state().hover_layer;
    assert!(hovered.is_some(), "the row's layer is hovered");
    h.run_steps(6);
    assert_eq!(h.state().hover_layer, hovered, "it rests");
    h.hover_at(row + egui::vec2(3.0, 0.0));
    h.run_steps(6);
    assert_eq!(h.state().hover_layer, hovered, "it moves within the row");
    h.hover_at(egui::pos2(500.0, 450.0));
    h.run_steps(6);
    assert_eq!(h.state().hover_layer, None, "the pointer left the panel");
}
