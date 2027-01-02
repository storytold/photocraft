//! Crystallize's Alt+C goes to the Cell Size number field (#27717).

use craft::host::target::Os;
use egui::{Event, Key, Modifiers, accesskit::Role};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};
use crate::new_layer_ui::testing::fields;

#[test]
fn alt_c_selects_the_cell_size_number_in_crystallize_only() {
    const CRYSTALLIZE: &str = "filter.pixelate.crystallize";
    for (command, os) in [(CRYSTALLIZE, Os::Windows), (CRYSTALLIZE, Os::Mac), ("filter.pixelate.mosaic", Os::Windows)] {
        let mut app = app();
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        let mut h = harness(app);
        crate::PhotocraftApp::setup_context(&h.ctx, Default::default());
        craft::ui::testing::windows::set_os(&h.ctx, os);
        let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
        h.run_steps(4);
        h.get_by_label("OK").focus();
        h.run_steps(2);
        assert!(h.get_by_label("OK").is_focused());
        h.key_press_modifiers(Modifiers::ALT, Key::C);
        h.run_steps(3);
        let cell = h.get_by_role_and_label(Role::SpinButton, "Cell Size");
        if os == Os::Mac || command != CRYSTALLIZE {
            assert!(!cell.is_focused());
            continue;
        }
        assert!(cell.is_focused());
        h.event(Event::Text("40".into()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert_eq!(fields(h.state(), id).number("cellSize"), Some(40.0));
        h.event(Event::ModifiersChanged(Modifiers::ALT));
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "Reset");
    }
}
