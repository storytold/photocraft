//! #18650: the focus edge in PhotoCraft's grey themes starts from the blue measured in the reference application. The
//! edge a pick in the filter-type dropdown draws and its contrast are checked in craft-layers
//! (`src/ui/filter/dropdown_focus_colour_tests.rs`); here PhotoCraft must run as the app those blues are kept for.

use craft::theme::{Appearance, Contrast, Mode, Rgba, Size, TextSize, builtins, resolve};
use craft::ui::runtime::env::Env;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

/// How close the Light theme's focus colour comes to its measured blue, in levels per channel.
const FEW_LEVELS: u8 = 3;

/// The summed per-channel distance between two opaque colours.
fn distance(a: Rgba, b: Rgba) -> u32 {
    a.0.iter().zip(b.0.iter()).take(3).map(|(x, y)| u32::from(x.abs_diff(*y))).sum()
}

/// The focus colour the suite gives `theme` for apps without PhotoCraft's own measurements.
fn suite_focus(theme: &AppTheme) -> Rgba {
    let def = builtins().iter().find(|def| def.id == *theme.id()).expect("a built-in theme");
    let mode = if theme.is_dark() { Mode::Dark } else { Mode::Light };
    let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    resolve(def, appearance, None).tokens.color.line.focus
}

#[test]
fn the_focus_edge_starts_from_the_measured_blue() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    // PhotoCraft's own blue, or the suite's where that one is as near; Light's blue already reaches 3:1, so it must be the
    // measured one to within a few levels per channel.
    for (theme, measured, own, exact) in [
        (AppTheme::pro(), "#0f64d2", true, false),
        (AppTheme::pro_medium(), "#0f64d2", false, false),
        (AppTheme::pro_light_gray(), "#1473e6", true, false),
        (AppTheme::pro_light(), "#1e76e3", false, true),
    ] {
        app.set_theme(&ctx, theme.clone());
        assert_eq!(app.ui.theme, theme, "{:?}: the app shows the theme", theme.id());
        let mut focus = Rgba::BLACK;
        crate::app::framework::keys_pass(&mut app, &ctx, egui::RawInput::default(), |ui| focus = Env::of_root(ui.ctx()).tokens.color.line.focus);
        let measured = Rgba::from_hex(measured).expect("a measured colour");
        let suite = suite_focus(&theme);
        let (ours, theirs) = (distance(focus, measured), distance(suite, measured));
        assert!(if own { ours < theirs } else { ours <= theirs }, "{:?}: {focus:?} against the suite's {suite:?}, measured {measured:?}", theme.id());
        if exact {
            let off = focus.0.iter().zip(measured.0.iter()).take(3).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
            assert!(off <= FEW_LEVELS, "{:?}: the measured blue already reaches 3:1, so the edge is {measured:?}, not {focus:?}", theme.id());
        }
    }
}
