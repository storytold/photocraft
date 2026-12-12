//! Escape from Preferences search follows Cancel, including while a query is typed.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::preferences::PrefValue;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::PhotocraftApp;

#[test]
fn escape_from_empty_matching_or_no_result_search_cancels_preferences() {
    for query in ["", "grid", "zzqx"] {
        let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
            app.background_jobs = false;
            super::open_preferences(&mut app, "tools");
            let before = app.session.prefs().interface.show_tooltips;
            assert!(super::set_draft(&mut app, "interface.showTooltips", PrefValue::Bool(!before)));
            app
        });
        h.run_steps(4);
        let saved = h.state().session.prefs().interface.show_tooltips;
        assert!(super::window_open(h.state()));
        let fields = h.state().framework.dialogs.get::<super::dialogs::PrefsDialog>().unwrap().json_fields().unwrap();
        assert_eq!(fields["values"]["interface"]["showTooltips"].as_bool(), Some(!saved), "the setting draft has changed");
        h.get_by_label("Search settings").click();
        if !query.is_empty() {
            h.event(egui::Event::Text(query.into()));
            h.run_steps(2);
        }
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(!super::window_open(h.state()), "one Escape closes Preferences with query {query:?}");
        assert_eq!(h.state().session.prefs().interface.show_tooltips, saved, "Cancel discards the draft setting change");
        super::open_preferences(h.state_mut(), "interface");
        h.run_steps(3);
        let fields = h.state().framework.dialogs.get::<super::dialogs::PrefsDialog>().unwrap().json_fields().unwrap();
        assert_eq!(fields["values"]["interface"]["showTooltips"].as_bool(), Some(saved), "reopening starts from the saved setting");
    }
}
