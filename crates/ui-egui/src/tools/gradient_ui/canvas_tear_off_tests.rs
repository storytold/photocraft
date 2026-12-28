//! #17498: a colour stop of a live gradient dragged off its line is kept at 99 px and removed at 100 px, either way as
//! one "Move color stop" History state. Measured in the reference application at 100 % zoom. The same distance past the
//! ends and the two stops a gradient keeps are craft-libs' `gradient_overlay` trials.

use egui::Modifiers;
use serde_json::json;

use super::canvas_testing::{document, drag, label, locations, states};

#[test]
fn a_stop_dragged_off_the_line_is_kept_at_99_px_and_removed_at_100_px() {
    let (mut app, _) = document("linear", [100.0, 300.0], [700.0, 300.0], json!([[0, "#000000"], [0.5, "#000000"], [1, "#000000"]]));
    for (to, left) in [([400.0, 399.0], vec![0.0, 0.5, 1.0]), ([400.0, 400.0], vec![0.0, 1.0])] {
        let count = states(&app);
        drag(&mut app, [400.0, 300.0], to, Modifiers::NONE);
        assert_eq!(locations(&mut app), left, "dragged to {to:?}");
        assert_eq!(states(&app), count + 1, "dragged to {to:?}: one History state");
        assert_eq!(label(&app).as_deref(), Some("Move color stop"), "dragged to {to:?}");
    }
}
