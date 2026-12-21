use super::*;

fn canvas(kind: Palette) -> u8 {
    Tokens::for_palette(kind).canvas.r()
}

#[test]
fn pasteboard_gets_lighter_from_darkest_to_lightest_brightness() {
    let steps = [canvas(Palette::Pro), canvas(Palette::ProMedium), canvas(Palette::ProLightGray), canvas(Palette::ProLight)];
    assert!(steps.windows(2).all(|w| w[0] < w[1]), "pasteboard greys must strictly lighten: {steps:?}");
}

#[test]
fn medium_brightness_has_its_own_pasteboard() {
    assert_ne!(canvas(Palette::ProMedium), canvas(Palette::Pro));
}

#[test]
fn pasteboard_is_neutral_grey_in_every_pro_brightness() {
    for kind in [Palette::Pro, Palette::ProMedium, Palette::ProLightGray, Palette::ProLight] {
        let c = Tokens::for_palette(kind).canvas;
        assert!(c.r() == c.g() && c.g() == c.b(), "{kind:?} pasteboard is not neutral grey");
    }
}

#[test]
fn light_pasteboards_stay_darker_than_their_panels() {
    for kind in [Palette::ProLightGray, Palette::ProLight] {
        let t = Tokens::for_palette(kind);
        assert!(t.canvas.r() < t.chrome.r(), "{kind:?} pasteboard should be darker than the panels");
    }
}

/// With the Default canvas colour the canvas draws the suite theme's surround, not the palette's `canvas` token; the
/// eyedropper's off-image sample and the floating windows' backdrop read the token, so both must be the same grey.
#[test]
fn drawn_pasteboard_is_the_palettes_canvas_in_every_pro_brightness() {
    for kind in [Palette::Pro, Palette::ProMedium, Palette::ProLightGray, Palette::ProLight] {
        let (id, dark) = kind.theme();
        let mode = if dark { "dark" } else { "light" };
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", serde_json::json!({"values": {"interface.appearanceMode": mode, "interface.darkTheme": id, "interface.lightTheme": id}}))
            .expect("pick the brightness theme");
        crate::canvas::testing::window(&mut app, egui::vec2(1200.0, 800.0));
        crate::canvas::testing::frame(&mut app);
        assert_eq!(app.ui.theme.tokens().canvas, Tokens::for_palette(kind).canvas, "{kind:?} is the theme on screen");
        let drawn = craft::ui::style::StyleCx::with_root(app.ctx(), |style| craft::ui::style::SurroundLook::of(style.tokens).fill);
        assert_eq!(drawn, Tokens::for_palette(kind).canvas, "{kind:?}: the drawn pasteboard and the theme's canvas");
    }
}
