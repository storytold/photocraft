//! Shift+Tab in Full Screen Mode shows the panels docked beside the toolbar and below the documents too (#28305).

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::probe;
use crate::{PhotocraftApp, state::Tool, theme::AppTheme};

#[test]
fn shift_tab_shows_the_left_column_and_the_bottom_row_over_the_canvas_without_the_toolbar() {
    let mut h: Harness<'static, Box<PhotocraftApp>> = Harness::builder().with_size(vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.session.edit_prefs(|p| {
            p.dialogs.insert(crate::dialogs::full_screen_notice::PREF.into(), json!({"skip": true}));
        });
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    for (id, params) in [
        ("window.panel.move", json!({"panel": "layers", "anchor": "toolbar", "zone": "right"})),
        ("window.panel.move", json!({"panel": "paths", "anchor": "canvas", "zone": "bottom"})),
        ("view.screenMode.fullScreen", json!({})),
    ] {
        crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
        h.run_steps(4);
    }
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    // The front tool of the Lasso slot, which the Selection Brush leads.
    let toolbar_shown = |h: &Harness<'_, Box<PhotocraftApp>>| h.query_all_by_label("Selection Brush Tool").next().is_some();
    let docks = |h: &Harness<'_, Box<PhotocraftApp>>| ["layers", "paths", "color"].map(|panel| probe::group_rect(h, panel));
    let shift_tab = |h: &mut Harness<'_, Box<PhotocraftApp>>| {
        h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
        h.run_steps(4);
    };
    let canvas = h.state().last_canvas_rect;
    assert_eq!(docks(&h), [None; 3], "Full Screen Mode hides every panel");

    shift_tab(&mut h);
    let [left, bottom, right] = docks(&h).map(|rect| rect.expect("the panel shows"));
    assert_eq!(h.state().last_canvas_rect, canvas, "the canvas stays under the panels");
    assert!(!toolbar_shown(&h), "the toolbar stays hidden");
    assert!((left.left() - canvas.left()).abs() < 2.0, "the left column stands at the screen edge: {left}");
    assert!(left.right() <= bottom.left() && bottom.right() <= right.left(), "the bottom row stands between them: {left} {bottom} {right}");
    assert!(canvas.contains_rect(bottom), "over the canvas: {bottom} in {canvas}");

    shift_tab(&mut h);
    assert_eq!(docks(&h), [None; 3], "Shift+Tab again hides them");
}
