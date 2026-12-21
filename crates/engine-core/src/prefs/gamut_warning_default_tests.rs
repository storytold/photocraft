use super::{TransparencyAndGamut, parse_hex};

#[test]
fn unparsable_gamut_colour_falls_back_to_the_default_colour() {
    let default = TransparencyAndGamut::default();
    let default_rgb = parse_hex(&default.gamut_warning_color).expect("the default colour is valid hex");
    assert_eq!(default.gamut_color(), default_rgb);

    let broken = TransparencyAndGamut { gamut_warning_color: "not a colour".into(), ..TransparencyAndGamut::default() };
    assert_eq!(broken.gamut_color(), default_rgb, "the canvas fallback is the prefs default, not a second literal");
}

#[test]
fn saved_gamut_colour_is_kept() {
    let saved = TransparencyAndGamut { gamut_warning_color: "#336699".into(), ..TransparencyAndGamut::default() };
    assert_eq!(saved.gamut_color(), [0x33, 0x66, 0x99]);
}
