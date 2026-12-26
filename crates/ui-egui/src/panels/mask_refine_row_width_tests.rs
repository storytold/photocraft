//! Refine actions must all fit at the default Properties width (#31682).

use egui_kittest::kittest::Queryable;

#[test]
fn the_refine_actions_wrap_inside_a_narrow_panel() {
    for width in [220.0, 290.0, 540.0] {
        for greyed in [true, false] {
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(width, 240.0)).build_ui(move |ui| super::refine_row(ui, greyed));
            crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
            h.run_steps(4);
            let mut previous = egui::Rect::NOTHING;
            for text in ["Select and Mask…", "Color Range…", "Invert"] {
                let rect = h.get_by_label(text).rect();
                assert!(rect.is_positive() && rect.left() >= 0.0 && rect.right() <= width, "{text} at {width}: {rect:?}");
                assert!(!previous.intersects(rect), "{text} overlaps its neighbour at {width}");
                previous = rect;
            }
        }
    }
}
