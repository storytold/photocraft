//! The Path Options gear's Color swatch (Path Selection #13279, the Pen): a click opens the Color
//! Picker, and OK stores the picked colour as the gear's `path_options` colour, the one the path
//! overlay draws with. Cancel leaves it alone.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::color_picker_ui::{self, PickTarget};
use crate::state::Tool;

const GEAR: &str = "Path Options";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(tool: Tool) -> H {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1800.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(6);
    h.state_mut().ui.tool = tool;
    h.run_steps(4);
    h
}

/// Opens the gear's popover and clicks its Color swatch: the "Color" node nearest the Thickness field.
fn click_swatch(h: &mut H) {
    h.query_all_by_label(GEAR).min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the gear").click();
    h.run_steps(4);
    let thickness = h
        .query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|node| node.accesskit_node().label().as_deref().is_some_and(|name| name.trim_end_matches(':') == "Thickness"))
        .expect("the gear opens Path Options")
        .rect();
    let distance = |r: egui::Rect| r.center().distance(thickness.center());
    h.query_all_by_label("Color").min_by(|a, b| distance(a.rect()).total_cmp(&distance(b.rect()))).expect("the Color swatch").click();
    h.run_steps(4);
}

fn picker(h: &H) -> Option<craft::ui::dialog::DialogId> {
    color_picker_ui::find(h.state(), |t| matches!(t, PickTarget::PathOptionsColor)).map(|(id, _)| id)
}

#[test]
fn the_color_swatch_opens_the_picker_and_ok_stores_the_colour() {
    for tool in [Tool::PathSelection, Tool::DirectSelection, Tool::Pen] {
        let mut h = harness(tool);
        assert_eq!(h.state().ui.tool_options.path_options.color, None, "{tool:?}: the theme's colour at first");
        click_swatch(&mut h);
        let id = picker(&h).unwrap_or_else(|| panic!("{tool:?}: the swatch opens the Color Picker"));
        // Main's title for this picker (#25246).
        h.get_by_role_and_label(egui::accesskit::Role::Dialog, "Color Picker (Path Color)");
        color_picker_ui::testing::set_color(h.state_mut(), id, "#3366cc");
        crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
        h.run_steps(4);
        assert_eq!(h.state().ui.tool_options.path_options.color, None, "{tool:?}: Cancel leaves it alone");

        click_swatch(&mut h);
        let id = picker(&h).unwrap_or_else(|| panic!("{tool:?}: the picker opens again"));
        color_picker_ui::testing::set_color(h.state_mut(), id, "#3366cc");
        crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
        h.run_steps(4);
        assert_eq!(h.state().ui.tool_options.path_options.color, Some([0x33, 0x66, 0xcc]), "{tool:?}: OK stores the picked colour");
    }
}
