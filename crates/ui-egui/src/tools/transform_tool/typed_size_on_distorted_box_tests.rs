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
