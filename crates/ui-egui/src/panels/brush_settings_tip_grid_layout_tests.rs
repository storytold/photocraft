//! #28353: the tip grid of Brush Settings shows at least five small tips in a row and takes the height a taller panel
//! adds. Brush Tip Shape stands for Dual Brush, which draws the same grid.

use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

/// The panel's opening width with the default font (#27443).
const WIDTH: f32 = 450.0;

/// The rects of the tips in view, found by the name and size in their accessible names, and the grid's own.
fn grid(h: &Harness<'static, Box<PhotocraftApp>>) -> (Vec<Rect>, Rect) {
    let room = h.get_by_label("Brush tips").rect();
    let presets = h.state().session.tools.presets.iter().map(|p| (p.name.clone(), format!("{} px", p.brush.size.round())));
    let names: Vec<String> = presets.map(|(name, size)| format!("{name}, {size}")).collect();
    let is_tip = |label: Option<String>| label.is_some_and(|label| names.contains(&label));
    (h.query_all_by(move |node| is_tip(node.label())).map(|n| n.rect()).collect(), room)
}

#[test]
fn the_tip_grid_shows_five_tips_a_row_and_takes_a_taller_panels_height() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.ui.brush_section = 0;
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(WIDTH, 700.0)).build_ui_state(
        move |ui, app| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(4);
    let (tips, short) = grid(&h);
    let first = tips.iter().map(|tip| tip.top()).reduce(f32::min).expect("the grid shows tips");
    let row = tips.iter().filter(|tip| (tip.top() - first).abs() < 1.0).count();
    assert!(row >= 5, "{row} tips in the first row: {tips:?}");

    h.set_size(vec2(WIDTH, 900.0));
    h.run_steps(4);
    let (_, tall) = grid(&h);
    assert!((tall.height() - short.height() - 200.0).abs() < 2.0, "200 pt more panel took the grid from {short:?} to {tall:?}");

    // Too short for the page: the grid keeps whole tips and the page scrolls.
    h.set_size(vec2(WIDTH, 260.0));
    h.run_steps(4);
    let (tips, least) = grid(&h);
    assert!(!tips.is_empty() && least.height() >= tips[0].height(), "a short panel's grid {least:?} cuts its tips {tips:?}");
}
