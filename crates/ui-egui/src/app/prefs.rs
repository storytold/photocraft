use super::{PhotocraftApp, theme};

impl PhotocraftApp {
    /// Shows `theme` and saves it as the theme of its mode, which becomes the appearance mode.
    pub fn set_theme(&mut self, ctx: &egui::Context, theme: theme::AppTheme) {
        if let Err(e) = self.save_theme(&theme) {
            self.ui.status = e;
        } else {
            self.apply_theme(ctx, theme);
        }
    }

    /// Saves `theme` as the theme of its mode's slot, and its mode as the appearance mode.
    pub(crate) fn save_theme(&mut self, theme: &theme::AppTheme) -> Result<(), String> {
        self.save_theme_choice(theme.id(), theme.is_dark())
    }

    /// Saves theme `id` as the theme of the dark or light slot, and that mode as the appearance
    /// mode: where every pick goes. The suite follows the preferences (`Framework::sync_theme`),
    /// and loads a library theme picked this way.
    fn save_theme_choice(&mut self, id: &craft::theme::ThemeId, dark: bool) -> Result<(), String> {
        let slot = if dark { "interface.darkTheme" } else { "interface.lightTheme" };
        let mode = if dark { "dark" } else { "light" };
        self.run("prefs.set", serde_json::json!({"values": {slot: id.as_str(), "interface.appearanceMode": mode}})).map(drop)
    }

    /// Refuses theme `id` for `ui.set` and Window › Theme when the suite doesn't know it.
    pub(crate) fn check_theme(&self, id: &craft::theme::ThemeId) -> Result<(), String> {
        match self.framework.theme_availability(id) {
            Err(why @ super::framework::ThemeUnavailable::Unknown) => Err(why.message(id)),
            _ => Ok(()),
        }
    }

    /// Picks theme `id` for the dark or light slot (one [`check_theme`](Self::check_theme)
    /// passed): shown now when the suite has it, else saved like an Appearance settings pick, and
    /// the suite's read of it shows it. Returns the note for a theme still loading.
    pub(crate) fn pick_theme(&mut self, ctx: &egui::Context, id: &craft::theme::ThemeId, dark: bool) -> Option<String> {
        let Err(why) = self.framework.theme_availability(id) else {
            let theme = self.framework.theme_for(id, dark, ctx);
            self.set_theme(ctx, theme);
            return None;
        };
        if let Err(e) = self.save_theme_choice(id, dark) {
            self.ui.status = e;
        }
        // The suite takes the pick now, so the slot reads as loading from this frame on and the
        // current look stays until the suite's read shows the theme.
        if self.framework.sync_theme(&mut self.session) {
            crate::prefs_ui::show_selected_theme(self, ctx);
        }
        Some(why.message(id))
    }

    pub(crate) fn apply_theme(&mut self, ctx: &egui::Context, theme: theme::AppTheme) {
        self.ui.theme = theme;
        theme::apply(ctx, &self.ui.theme);
    }

    /// Follows the theme selection the suite's folder holds, shared with the other Craft apps, in
    /// place of the in-memory selection the app starts with. The desktop app calls it at startup;
    /// `own` keeps the suite in a folder of the app's own (portable mode) instead of the shared one.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_suite(&mut self, ctx: &egui::Context, own: Option<&std::path::Path>) {
        self.framework.open_suite(ctx, own);
    }
}

impl PhotocraftApp {
    /// Install the app's icons, fonts, image loaders and the theme. Call from the app creator
    /// (and again for a replacement Context) before the first `run_ui` so the very first frame
    /// renders; otherwise `logic` does it and the first frame is skipped. A context set up here
    /// does not watch the desktop's appearance: a window's context, a replacement one included,
    /// goes through [`setup_window`](Self::setup_window).
    pub fn setup_context(ctx: &egui::Context, theme: theme::AppTheme) {
        Self::setup(ctx, theme, None, None, None, None);
    }

    /// [`setup_context`](Self::setup_context) with the window system `windows`: a test desktop
    /// that lists monitors.
    #[cfg(test)]
    pub(crate) fn setup_context_with(ctx: &egui::Context, theme: theme::AppTheme, windows: std::sync::Arc<dyn craft::window::system::WindowSystem>) {
        Self::setup(ctx, theme, None, None, None, Some(windows));
    }

    /// [`setup_context`](Self::setup_context) for a window whose frame the platform decided
    /// (`decision`): the runtime installs the frame's look with the fonts and follows the
    /// desktop's appearance settings, and the dialogs that open their own window keep their size and
    /// place in the settings folder `settings`.
    pub fn setup_window(ctx: &egui::Context, theme: theme::AppTheme, decision: craft::window::policy::Decision, settings: Option<&std::path::Path>) {
        Self::setup(ctx, theme, Some(decision), settings, None, None);
    }

    /// Like [`setup_window`](Self::setup_window), with the saved language, font size and scale
    /// applied before the first pass, and the window system `windows` in place of the platform's
    /// own, which lists no monitors. The desktop app gives one that lists the connected monitors
    /// (`craft::ui::shell::embed::listed_monitors`): menus and dialogs then stay on the part of the
    /// window its monitor shows, and the runtime reopens a floating panel's window on the monitor it
    /// was left on, or, when that one is gone, moved onto a connected monitor (the nearest one, by
    /// craft's `placement::place`) instead of off every screen (#13599).
    pub fn setup_window_with_preferences(
        ctx: &egui::Context,
        theme: theme::AppTheme,
        decision: craft::window::policy::Decision,
        settings: Option<&std::path::Path>,
        interface: &photocraft_engine::prefs::Interface,
        windows: std::sync::Arc<dyn craft::window::system::WindowSystem>,
    ) {
        Self::setup(ctx, theme, Some(decision), settings, Some(interface), Some(windows));
    }

    /// The one setup every entry point runs.
    fn setup(
        ctx: &egui::Context,
        theme: theme::AppTheme,
        frame: Option<craft::window::policy::Decision>,
        settings: Option<&std::path::Path>,
        interface: Option<&photocraft_engine::prefs::Interface>,
        windows: Option<std::sync::Arc<dyn craft::window::system::WindowSystem>>,
    ) {
        if let Some(interface) = interface {
            crate::i18n::set_context_language(ctx, &interface.language);
            theme::set_ui_font_size(ctx, interface.ui_font_size);
            let zoom = crate::prefs_ui::interface_zoom(interface.ui_scale, ctx);
            // Before the first pass, the viewport needs the saved zoom immediately.
            ctx.options_mut(|options| options.zoom_factor = zoom);
        }
        crate::icons::register();
        theme::install_runtime(ctx, frame, settings, windows);
        egui_extras::install_image_loaders(ctx);
        theme::apply(ctx, &theme);
        // egui's own ⌘+ / ⌘- / ⌘0 scale the whole interface; PhotoCraft zooms the canvas instead
        // (shortcuts.rs), like Photoshop.
        // egui's own quit is Command+Q matched loosely, so Ctrl+Alt+Q (AltGr+Q, `@` on a German
        // layout) closed the window (#10917). Ctrl+Q still quits through File › Exit, which wants
        // the exact modifiers; only the Mac keeps egui's ⌘Q.
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            o.quit_shortcuts = vec![egui::KeyboardShortcut::new(egui::Modifiers::MAC_CMD, egui::Key::Q)];
        });
        // A pointer move that changes nothing under the pointer runs no frame (#17148).
        craft::ui::runtime::pointer::gate_pointer_moves(ctx);
        // Moving a window changes nothing it shows, so a move runs no frame (#18000).
        ctx.set_window_move_needs_pass(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_engine::prefs::{Interface, UiFontSize, UiScale};

    #[test]
    fn saved_interface_preferences_apply_to_first_pass_fonts() {
        let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(2.0);
        ctx.input_mut(|state| state.raw = input.clone());
        let interface = Interface { language: "ja".into(), ui_font_size: UiFontSize::Large, ui_scale: UiScale::P100, ..Default::default() };
        PhotocraftApp::setup(&ctx, theme::AppTheme::default(), None, None, Some(&interface), None);
        ctx.run_ui(input, |ui| {
            assert_eq!(crate::i18n::current(), crate::i18n::Lang::from_pref("ja"));
            assert_eq!(ui.ctx().pixels_per_point(), 1.0);
            ui.ctx().fonts(|fonts| {
                let definitions = fonts.definitions();
                assert!(definitions.families.contains_key(&egui::FontFamily::Name("medium".into())));
                assert!((definitions.font_data["Inter"].tweak.scale - 16.0 / 12.0).abs() < 0.001);
            });
        })
        .textures_delta
        .clear();
    }
}
