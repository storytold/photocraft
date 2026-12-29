//! #11735: the readout menu of a Color Sampler's cell in the Info panel.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::info::info_panel;

#[test]
fn a_cells_menu_sets_how_that_sampler_reads() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    for x in [5, 15, 25] {
        app.run("view.colorSamplers.add", json!({"x": x, "y": 5})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(420.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(2);

    let at = |h: &Harness<'_, Box<PhotocraftApp>>, n: usize| h.get_by_label(&format!("#{n} Color Readout")).rect().center();
    assert!((at(&h, 1).y - at(&h, 2).y).abs() < 1.0 && at(&h, 2).x > at(&h, 1).x, "two cells in a row");
    assert!(at(&h, 3).y > at(&h, 1).y && (at(&h, 3).x - at(&h, 1).x).abs() < 1.0, "the third starts the next row");

    for (row, readout) in [("HSL Color", json!([0, 76, 49])), ("RGB Color", json!([220, 30, 30])), ("16-bit (0-32768)", json!([28270, 3855, 3855]))] {
        h.get_by_label("#2 Color Readout").click();
        h.run_steps(2);
        h.get_by_label(row).click();
        h.run_steps(2);
        let list = h.state_mut().run("view.colorSamplers.list", json!({})).unwrap();
        assert_eq!(list["samplers"][1]["readout"]["values"], readout, "{row}");
        assert_eq!(list["samplers"][0]["mode"], "actual", "the others keep theirs");
        // The cell itself shows the picked mode's values: percent signs only stand on HSL's.
        let shown =
            |text: &str| h.query_all_by_role(Role::Label).any(|n| [n.accesskit_node().value(), n.accesskit_node().label()].contains(&Some(text.into())));
        assert_eq!((shown("76%"), shown("28270")), (row == "HSL Color", row.starts_with("16-bit")), "{row}");
    }
    h.get_by_label("#2 Color Readout").click();
    h.run_steps(2);
    let checked: Vec<_> = h
        .query_all_by_role(Role::MenuItemRadio)
        .filter(|row| row.accesskit_node().toggled() == Some(Toggled::True))
        .filter_map(|row| row.accesskit_node().label())
        .collect();
    assert_eq!(checked, ["RGB Color", "16-bit (0-32768)"]);
}
