//! Which Image › Mode entries a Multichannel document offers depends on its ink channels (#30417).
use photocraft_color::ColorMode;
use serde_json::json;

/// A Multichannel document with `inks` ink channels.
fn multichannel(inks: usize) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.edit("setup", |doc, _| {
        doc.channels.truncate(inks);
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn colour_modes_need_enough_inks_and_32_bits_is_never_offered() {
    for (inks, rgb_lab, cmyk) in [(1, false, false), (2, false, false), (3, true, false), (4, true, true)] {
        let mut s = multichannel(inks);
        let (before, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let entries =
            [("image.mode.rgb", rgb_lab), ("image.mode.lab", rgb_lab), ("image.mode.cmyk", cmyk), ("image.mode.bits32", false), ("image.mode.grayscale", true)];
        for (id, on) in entries {
            assert_eq!(s.is_enabled(id), on, "{id} with {inks} inks");
            if !on {
                assert!(s.disabled_reason(id).is_some(), "{id} with {inks} inks");
                assert!(s.execute(id, json!({})).is_err(), "{id} with {inks} inks");
                assert_eq!(s.active().unwrap().doc, before, "{id} with {inks} inks");
                assert_eq!(s.active().unwrap().history.past_len(), steps);
            }
        }
        assert!(s.is_enabled("image.mode.bits16"), "{inks} inks");
        assert_eq!(s.active().unwrap().doc.mode, ColorMode::Multichannel);
    }
}
