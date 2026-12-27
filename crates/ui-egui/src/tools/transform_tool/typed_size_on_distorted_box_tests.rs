//! A linked W typed on a distorted Free Transform box scales it evenly (#28334). The case about the centre was measured
//! in the reference application.

use super::distorted_box_position_tests::{drag, opened};
use super::smart_object_reopen_bar_tests::{shown, type_and_measure};

#[test]
fn a_linked_width_typed_on_a_distorted_box_keeps_its_shape_about_any_reference_point() {
    let mut h = opened([200, 200, 500, 300], "edit.transform.distort");
    drag(&mut h, [200.0, 200.0], [300.0, 250.0]);
    // The reference point in the centre, then on a corner.
    for (corner, typed) in [(None, 50.0), (Some(3), 100.0)] {
        if let Some(i) = corner {
            h.state_mut().ui.transform.as_mut().unwrap().edit_box(|state| state.pivot = state.quad[i]);
            h.run_steps(3);
        }
        let ([x, y, w, _, angle], start) = (shown(&h), *h.state().ui.transform.as_ref().unwrap().session.state());
        type_and_measure(&mut h, "Width", &typed.to_string());
        let now = h.state().ui.transform.as_ref().unwrap().session.state().quad;
        let want = start.quad.map(|q| start.pivot + (q - start.pivot) * (typed / w));
        assert!(now.iter().zip(want).all(|(a, b)| a.distance(b) < 0.02), "about {:?}: {now:?}, not {want:?}", start.pivot);
        assert_eq!(shown(&h), [x, y, typed, typed, angle]);
    }
}

#[test]
fn physical_size_with_pixel_rulers_uses_document_resolution() {
    let mut h = super::distorted_box_position_tests::opened_at([100, 100, 300, 150], "edit.freeTransform", 300);
    h.state_mut().ui.tool_options.transform.size_unit = Some(craft::ui::runtime::env::UnitKind::Inches);
    h.run_steps(4);
    let [x, y, w, height, _] = shown(&h);
    assert_eq!([x, y, w, height], [250.0, 175.0, 1.0, 0.5]);
    type_and_measure(&mut h, "Width", "2");
    let quad = h.state().ui.transform.as_ref().unwrap().session.state().quad;
    assert!((quad[1].distance(quad[0]) - 600.0).abs() < 0.01);
}
