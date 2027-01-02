//! Pointillize's Cell Size access key moves the keyboard from Seed to the number field (#31659).

use craft::host::target::Os;
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn pointillize_alt_c_selects_cell_size_but_leaves_option_c_alone() {
    for os in [Os::Windows, Os::Mac] {
        let mut app = app();
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width":64, "height":64})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        craft::ui::testing::windows::set_os(&h.ctx, os);
        let id = crate::filter_dialog::open(h.state_mut(), "filter.pixelate.pointillize").unwrap();
        h.run_steps(4);
        h.get_by_role_and_label(Role::SpinButton, "Seed").click();
        h.run_steps(2);
        assert!(h.get_by_role_and_label(Role::SpinButton, "Seed").is_focused());
        let before = fields(h.state(), id).number("cellSize");
        h.key_press_modifiers(Modifiers::ALT, Key::C);
        h.run_steps(3);
        assert_eq!(fields(h.state(), id).number("cellSize"), before);
        if os == Os::Mac {
            assert!(h.get_by_role_and_label(Role::SpinButton, "Seed").is_focused());
            continue;
        }
        assert!(h.get_by_role_and_label(Role::SpinButton, "Cell Size").is_focused());
        h.event(Event::Text("40".into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!(fields(h.state(), id).number("cellSize"), Some(40.0));
        h.get_by_label("Cancel").click_modifiers(Modifiers::ALT);
        h.run_steps(4);
        assert_eq!(fields(h.state(), id).number("cellSize"), before);
    }
}
