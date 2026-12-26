//! The alternate key enters the same New dialog without replacing the menu shortcut (#31075).
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use craft::ui::patterns::form_dialogs::HostedNewDocument;
use egui::{Key, Modifiers};

#[test]
fn new_accepts_the_alternate_unless_the_user_bound_it_elsewhere() {
    for (alt, custom) in [(false, false), (true, false), (true, true)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        assert_eq!(super::default_shortcut("file.new").as_deref(), Some("Cmd+N"));
        if custom {
            app.session.prefs.edit(|prefs| {
                prefs.shortcuts.insert("edit.copy".into(), "Cmd+Alt+N".into());
            });
        }
        let mut h = app_harness(app);
        tap(&mut h, Key::N, Modifiers { alt, ..Modifiers::COMMAND });
        assert_eq!(h.state().framework.dialogs.is_open::<HostedNewDocument>(), !custom, "alt={alt}, custom={custom}");
    }
}
