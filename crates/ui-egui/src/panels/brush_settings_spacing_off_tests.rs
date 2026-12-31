//! #28357: with Spacing off in Brush Settings its field is empty; the stored value stays.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::PhotocraftApp;
use crate::state::Tool;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Brush Settings panel on its tip page, for a Brush with 37 % spacing.
fn panel() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool = Tool::Brush;
    app.ui.brush_section = 0;
    app.session.tools.brush.spacing = 0.37;
    app.session.tools.brush.spacing_enabled = true;
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 820.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if !ready {
                PhotocraftApp::setup_context(ui.ctx(), AppTheme::pro_medium());
                ready = true;
                return;
            }
            (crate::panels::registry::entry("brushSettings").expect("the Brush Settings panel").body)(app, ui);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// Whether the Spacing row's number field and slider are greyed, and the value they show.
fn row(h: &H) -> [(bool, Option<f64>); 2] {
    [Role::SpinButton, Role::Slider].map(|role| {
        let node = h
            .query_all_by_role(role)
            .find(|node| node.accesskit_node().label().is_some_and(|name| name.starts_with("Spacing")))
            .unwrap_or_else(|| panic!("the Spacing {role:?}"));
        let node = node.accesskit_node();
        (node.is_disabled(), node.numeric_value())
    })
}

#[test]
fn the_field_is_empty_while_spacing_is_off_and_shows_the_stored_value_again() {
    let mut h = panel();
    assert_eq!(row(&h), [(false, Some(37.0)); 2]);
    for on in [false, true] {
        h.get_by_role_and_label(Role::CheckBox, "Spacing").click();
        h.run_steps(3);
        assert_eq!(row(&h), if on { [(false, Some(37.0)); 2] } else { [(true, None); 2] }, "Spacing on: {on}");
        let brush = &h.state().session.tools.brush;
        assert_eq!((brush.spacing, brush.spacing_enabled), (0.37, on), "the stored spacing stays");
    }
}
