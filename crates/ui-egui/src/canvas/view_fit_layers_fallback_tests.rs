use super::{DRect, Rect64, layer_fit_bounds};

#[test]
fn empty_or_partly_overhanging_layers_request_document_fit() {
    let canvas = DRect::new(0, 0, 1200, 800);
    let edge = DRect::new(1150, 300, 1250, 380);
    for bounds in [DRect::EMPTY, edge] {
        assert_eq!(layer_fit_bounds(bounds, canvas, true), Rect64::ZERO);
    }
    assert_eq!(layer_fit_bounds(edge, canvas, false), Rect64::new(1150., 300., 1250., 380.));
    for bounds in [DRect::new(100, 100, 200, 180), DRect::new(1250, 300, 1350, 380), DRect::new(-10, -10, 1210, 810)] {
        assert_ne!(layer_fit_bounds(bounds, canvas, true), Rect64::ZERO);
    }
}
