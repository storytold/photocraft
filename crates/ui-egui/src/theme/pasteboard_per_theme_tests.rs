use super::*;

fn canvas(kind: Palette) -> u8 {
    Tokens::for_palette(kind).canvas.r()
}

#[test]
fn pasteboard_gets_lighter_from_darkest_to_lightest_brightness() {
    let steps = [canvas(Palette::Pro), canvas(Palette::ProMedium), canvas(Palette::ProLightGray), canvas(Palette::ProLight)];
    assert!(steps.windows(2).all(|w| w[0] < w[1]), "pasteboard greys must strictly lighten: {steps:?}");
}

/// The reference application's greys for the four brightnesses: #191919, #282828, #6c6c6c, #939393.
#[test]
fn pasteboard_greys_are_the_reference_values() {
    for (kind, grey) in [(Palette::Pro, 0x19), (Palette::ProMedium, 0x28), (Palette::ProLightGray, 0x6c), (Palette::ProLight, 0x93)] {
        assert_eq!(Tokens::for_palette(kind).canvas, Color32::from_rgb(grey, grey, grey), "{kind:?} pasteboard grey");
    }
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

/// The ink of the painted text `name`.
fn ink_of(shape: &egui::Shape, name: &str) -> Option<Color32> {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| ink_of(shape, name)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|clipped| ink_of(&clipped.shape, name)),
        egui::Shape::Text(text) if text.galley.text() == name => Some(text.override_text_color.unwrap_or_else(|| {
            let color = text.galley.job.sections.first().map(|section| section.format.color);
            color.filter(|color| *color != Color32::PLACEHOLDER).unwrap_or(text.fallback_color)
        })),
        _ => None,
    }
}

/// Artboard names are small text drawn straight on the pasteboard, the active board's and the others' in their own ink.
#[test]
fn artboard_names_read_on_the_pasteboard_in_every_pro_brightness() {
    use craft::theme::{Rgba, contrast_ratio};
    for kind in [Palette::Pro, Palette::ProMedium, Palette::ProLightGray, Palette::ProLight] {
        let (id, dark) = kind.theme();
        let mode = if dark { "dark" } else { "light" };
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", serde_json::json!({"values": {"interface.appearanceMode": mode, "interface.darkTheme": id, "interface.lightTheme": id}}))
            .expect("pick the brightness theme");
        app.run("file.new", serde_json::json!({"width": 450, "height": 200})).expect("a document");
        for (name, x) in [("First board", 0), ("Second board", 250)] {
            app.run("layer.new.artboard", serde_json::json!({"rect": [x, 0, 200, 200], "name": name})).expect("a board");
        }
        crate::canvas::testing::window(&mut app, egui::vec2(1200.0, 800.0));
        crate::canvas::testing::shown(&mut app);
        let paint = |app: &mut crate::PhotocraftApp| {
            app.canvas_tools.frames.as_mut().expect("the frames ran").record_paint();
            crate::canvas::testing::frame(app);
            app.canvas_tools.frames.as_mut().and_then(|frames| frames.take_paint()).expect("the frame was recorded")
        };
        let painted = paint(&mut app);
        let ground = Tokens::for_palette(kind).canvas;
        let inks = ["First board", "Second board"].map(|name| {
            let ink = painted.shapes.iter().find_map(|clipped| ink_of(&clipped.shape, name)).unwrap_or_else(|| panic!("{kind:?}: {name} is painted"));
            let ratio = contrast_ratio(Rgba::from(ink), Rgba::from(ground));
            assert!(ratio >= 4.5, "{kind:?}: {name} in {ink:?} on {ground:?} is {ratio:.2}:1");
            ink
        });
        assert_ne!(inks[0], inks[1], "{kind:?}: the active board's name stands out from the other's");
    }
}
