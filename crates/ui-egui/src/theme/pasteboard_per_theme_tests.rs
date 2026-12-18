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
