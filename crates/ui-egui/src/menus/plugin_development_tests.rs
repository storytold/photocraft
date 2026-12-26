//! #30807: the developer mode preference shows the Plugins menu's Development submenu from the next start of the app on.

use super::PhotocraftApp;

#[test]
fn the_development_submenu_follows_developer_mode_after_a_restart() {
    let start = |on: bool| {
        let mut session = photocraft_engine::Session::new();
        session.edit_prefs(|p| p.plug_ins.enable_developer_mode = on);
        let mut app = PhotocraftApp::new(session, Default::default());
        super::development::frame_starts(&mut app);
        app
    };
    let shows = |app: &PhotocraftApp| super::fresh_bar(app).menus.iter().any(|menu| menu.title == "Plugins");
    for on in [false, true] {
        let mut app = start(on);
        assert_eq!(shows(&app), on);
        app.session.edit_prefs(|p| p.plug_ins.enable_developer_mode = !on);
        assert_eq!(shows(&app), on, "until the next start");
    }
}
