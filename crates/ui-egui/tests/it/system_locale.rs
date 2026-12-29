//! Give the OS's UI-language preferences to the test hook (the test build of `i18n` does not read the
//! platform) and check that the first-launch Auto path resolves them as the app does.
#![cfg(not(target_arch = "wasm32"))]

use egui_kittest::{Harness, kittest::Queryable};
use photocraft_ui_egui::{PhotocraftApp, i18n};

#[test]
fn native_first_launch_follows_os_ui_preferences() {
    let tags: Vec<String> = match std::env::var("PHOTOCRAFT_LOCALE").ok().filter(|tag| !tag.trim().is_empty()) {
        Some(tag) => vec![tag],
        None => sys_locale::get_locales().take(64).collect(),
    };
    let valid: Vec<&str> = tags
        .iter()
        .filter(|tag| tag.len() <= 128 && tag.trim().bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'@')))
        .map(|tag| tag.trim())
        .collect();
    let expected = valid.iter().find_map(|tag| i18n::lang_from_tag(tag)).unwrap_or(i18n::Lang::EN);
    eprintln!("native UI-language preferences: {tags:?}; resolved: {}", expected.code());
    i18n::with_system_tags(&valid, || {
        let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            if cfg!(target_os = "macos") {
                // The menus are native there; the in-window bar shows the title read below.
                craft::ui::testing::windows::set_os(&cc.egui_ctx, craft::host::target::Os::Linux);
            }
            crate::longer_scratch_wait();
            PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default())
        });
        h.run_steps(4);
        assert_eq!(h.state().session.prefs().interface.language, "auto");
        assert_eq!(i18n::current(), expected, "native language preferences: {tags:?}");
        assert!(h.query_by_label(i18n::tr(expected, "File")).is_some(), "the first-launch menu must use the OS UI language");
    });
}
