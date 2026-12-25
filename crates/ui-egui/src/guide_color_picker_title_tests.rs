//! #31237: the colour picker that View › Guides › New Guide's Custom… colour opens is titled "Color Picker (Guides
//! Color)", naming the picker once; it used to read "Color Picker (Color Picker (Guides))". A picker asked for by a
//! colour's name keeps its title.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole window over a small document, with `open` run once it stands.
fn harness(open: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app
    });
    h.run_steps(4);
    open(h.state_mut());
    h.run_steps(4);
    h
}

fn dialog_titles(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Dialog).filter_map(|node| node.accesskit_node().label()).collect()
}

/// Picks `choice` in the open dialog's Color menu.
fn choose_color(h: &mut H, choice: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Color").click();
    h.run_steps(3);
    h.get_by_label(choice).click();
    h.run_steps(6);
}

#[test]
fn new_guides_custom_colour_names_the_picker_once() {
    let mut h = harness(|app| {
        crate::new_guide_ui::open(app);
    });
    choose_color(&mut h, "Custom…");
    let titles = dialog_titles(&h);
    assert!(titles.iter().any(|t| t == "Color Picker (Guides Color)"), "{titles:?}");
    assert!(!titles.iter().any(|t| t.contains("Color Picker (Color Picker")), "{titles:?}");
}

#[test]
fn a_picker_asked_for_by_a_colour_name_keeps_its_title() {
    let titled = super::color_picker_ui::title_for("Mask Color");
    assert_eq!(titled, "Color Picker (Mask Color)");
    assert!(super::color_picker_ui::is_picker_title(&titled), "a whole picker title is recognised");
    assert!(!super::color_picker_ui::is_picker_title("Mask Color"), "a colour's name is not");
}
