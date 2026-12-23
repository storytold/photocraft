//! The captions of the shape task bar's Corner radius popover show whole (#29094).

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, LabelScheme, Props as _, Show as _, ShowContainer as _};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::popover::Popover;
use craft::ui::runtime::env::Label;
use craft::ui::text::NumberField;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;

use crate::PhotocraftApp;

/// The left edges of the popover's fields for `first` (every corner) and Top Left, from the fields' group, and the
/// distance `first` needs before its field where the row has room to spare.
fn starts(first: &'static str) -> ([f32; 2], f32) {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_ui(move |ui| {
        FieldGroup::new("Roomy").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            Field::new(first).show(ui, |ui, _| NumberField::new("Roomy field", Bind::given(Some(0.0))).show(ui));
        });
        let opener = Button::new("Opener").show(ui).response;
        let mut open = true;
        let _ = Popover::new("Popover", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            let (all, top_left) = (Label::from(first), Label::from("Top Left"));
            super::radius_fields(ui, &Label::from("Fields"), &[(&all, Some(0.0), None), (&top_left, Some(0.0), Some(0))], &mut super::Run::default());
        });
    });
    h.run_steps(6);
    let left = |role: Role, name: &str| h.get_by_role_and_label(role, name).rect().min.x;
    let group = left(Role::Group, "Fields");
    ([left(Role::SpinButton, first) - group, left(Role::SpinButton, "Top Left") - group], left(Role::SpinButton, "Roomy field") - left(Role::Group, "Roomy"))
}

#[test]
fn a_caption_wider_than_its_field_shows_whole_and_the_fields_line_up() {
    for caption in ["Corner radius", "A caption much longer than the field beside it"] {
        let ([all, top_left], needs) = starts(caption);
        assert!(all > needs - 0.1, "{caption:?} has {all} points before its field and needs {needs}");
        assert!((all - top_left).abs() < 0.1, "the fields share one left edge: {all} and {top_left}");
    }
}
