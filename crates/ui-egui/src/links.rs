//! Community and project links: the Help menu, the About dialog, the start screen and the title
//! bar all open these. URLs follow the crafting-app pattern (`getartcraft.com/apps/<app>`,
//! `github.com/storytold/<app>`).

use serde_json::{Value, json};

use crate::PhotocraftApp;

pub const DISCORD: &str = "https://discord.gg/artcraft";
pub const ARTCRAFT_WEBSITE: &str = "https://getartcraft.com";
pub const APP_PAGE: &str = "https://getartcraft.com/apps/photocraft";
pub const TUTORIALS: &str = "https://getartcraft.com/tutorials";
pub const GITHUB: &str = "https://github.com/storytold/photocraft";
pub const ISSUES: &str = "https://github.com/storytold/photocraft/issues";
/// The user guide page about painting on a Smart Object (`docs/user/guides/paint-on-a-smart-object.md`), which the
/// Classic gradient's Smart Object alert opens with Learn More (#12584).
pub const SMART_OBJECT_HELP: &str = "https://getartcraft.com/docs/photocraft/guides/paint-on-a-smart-object";

/// Help-menu link commands: (id, url). Labels live in `menus::UI_COMMANDS`.
pub const COMMANDS: &[(&str, &str)] =
    &[("help.discord", DISCORD), ("help.website", APP_PAGE), ("help.artcraftWebsite", ARTCRAFT_WEBSITE), ("help.github", GITHUB), ("help.reportIssue", ISSUES)];

pub fn url_for(id: &str) -> Option<&'static str> {
    static URLS: std::sync::OnceLock<std::collections::HashMap<&'static str, &'static str>> = std::sync::OnceLock::new();
    URLS.get_or_init(|| {
        let mut urls = std::collections::HashMap::new();
        for &(id, url) in COMMANDS {
            urls.entry(id).or_insert(url);
        }
        urls
    })
    .get(id)
    .copied()
}

/// Open `url` in the system browser (a new tab on the web) and note it in the status bar. Prefers
/// the platform `open_url` service (reliable on Windows/macOS/Linux); falls back to `ctx.open_url`.
pub fn open(app: &mut PhotocraftApp, ctx: &egui::Context, url: &str) -> Value {
    let opened = app.services.open_url.as_ref().map(|f| f(url).is_ok()).unwrap_or(false);
    if !opened {
        ctx.open_url(egui::OpenUrl::new_tab(url));
    }
    let template = "Opened {url}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("url", url)]);
    json!({"url": url})
}

/// Open a saved local file through the platform `open_url` service (no-op when unset, as on
/// the web), reporting a failure in the status bar without failing the save.
pub fn open_file(app: &mut PhotocraftApp, path: &str) {
    let Some(open_url) = app.services.open_url.as_ref() else { return };
    if let Err(e) = open_url(path) {
        app.ui.status = e;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_links_preference_updates_menus_search_and_about() {
        use craft::keymap::CommandRef;
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let initial_about = crate::credits::about_info(&app);
        for on in [true, false, true] {
            app.run("prefs.set", json!({"path": "interface.showProjectLinks", "value": on})).unwrap();
            for &(id, _) in COMMANDS {
                assert_eq!(crate::menus::model(&mut app, &ctx).rows().iter().any(|row| row.command.id == id), on, "the already-built menu: {id}");
                assert_eq!(crate::native_menu::laid_out(&mut app, &ctx).bar.find(&CommandRef::new(id)).is_some(), on, "native Help: {id}");
                assert_eq!(crate::menus::help_entries(&mut app, &ctx).iter().any(|entry| entry.command().id == id), on, "command search: {id}");
            }
            let rows = crate::menus::menu_rows(&app);
            for id in ["help.about", "help.systemInfo", "help.checkForUpdates"] {
                assert!(rows.iter().any(|row| row.command.id == id), "{id} remains visible");
            }
            let about = crate::credits::about_info(&app);
            assert_eq!(about.community.is_some(), on);
            assert_eq!(!about.links.is_empty(), on);
            assert_eq!(about.version, initial_about.version);
            assert_eq!(about.blurb, initial_about.blurb);
            if !on {
                app.menu_show_all.full = Some("Help".into());
                assert!(crate::menus::menu_rows(&app).iter().all(|row| url_for(&row.command.id).is_none()), "Show All cannot restore opted-out links");
                app.menu_show_all.full = None;
            }
        }
    }

    #[test]
    fn links_open_through_the_platform_service() {
        // Issue #14: links (Help menu, Discord button, start-page links) must open in the browser.
        // They route through the `open_url` service rather than the unreliable `ctx.open_url`.
        use std::sync::{Arc, Mutex};
        let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let rec = opened.clone();
        let services = crate::Services {
            open_url: Some(Box::new(move |u: &str| {
                rec.lock().unwrap().push(u.to_string());
                Ok(())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
        let ctx = app.ctx().clone();
        // Every Help-menu link id reaches the service with its URL.
        for (id, url) in COMMANDS {
            crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
            assert_eq!(opened.lock().unwrap().last().map(String::as_str), Some(*url), "{id}");
        }
        // The direct open() helper (Discord button / start-page links) also uses it.
        open(&mut app, &ctx, DISCORD);
        assert_eq!(opened.lock().unwrap().last().map(String::as_str), Some(DISCORD));
    }
}
