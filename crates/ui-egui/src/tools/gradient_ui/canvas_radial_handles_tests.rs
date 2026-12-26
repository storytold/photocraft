//! #17502: on a Radial live gradient the centre moves the whole gradient and the circle sets the radius, as the end
//! point does.

use egui::Modifiers;
use serde_json::json;

use super::canvas_testing::{assert_line, document, drag, get, label, states};

#[test]
fn a_radial_centre_moves_the_whole_gradient_and_its_circle_sets_the_radius() {
    let (mut app, _) = document("radial", [400.0, 300.0], [600.0, 300.0], json!([[0, "#000000"], [1, "#ffffff"]]));
    // The circle's left point, 50 px away from the centre: the radius grows along the line's own direction. Then the
    // centre.
    let drags = [
        ([200.0, 300.0], [150.0, 300.0], [400.0, 300.0], [650.0, 300.0], "Move endpoint"),
        ([400.0, 300.0], [450.0, 350.0], [450.0, 350.0], [700.0, 350.0], "Move gradient"),
    ];
    for (press, to, start, end, name) in drags {
        let count = states(&app);
        drag(&mut app, press, to, Modifiers::NONE);
        assert_line(&get(&mut app), start, end, name);
        assert_eq!(states(&app), count + 1, "{name}: one History state");
        assert_eq!(label(&app).as_deref(), Some(name));
    }
}
