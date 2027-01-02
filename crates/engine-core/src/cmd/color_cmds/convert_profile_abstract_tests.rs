//! #27658: Convert to Profile with an abstract profile applies its effect (document profile →
//! Lab → abstract profile → document profile) and keeps the document's mode and profile. No
//! document ends up tagged with the abstract profile. The profile is generated here as the issue
//! describes the measured one: Lab to Lab, it keeps L and halves a and b (ICC v2.1, one 16-bit
//! table with two grid points per input and straight curves, so it is exact between its corners).

use super::convert_profile_device_link_tests::{
    PATCHES, State, doc, fill_levels, icc, identity, layers, levels, near, patches, patches_with_smart_object, profile_file, state,
};
use super::convert_profile_multichannel_tests::lut16;
use super::*;

const HALVE: &str = "Halve a and b";

/// Lab to Lab in the legacy 16-bit encoding (0x8000 is a or b = 0): L stays, a and b move half
/// way to neutral.
fn halving_table() -> Vec<u8> {
    let half = |at: u8| if at == 0 { 0x4000 } else { 0xC000 };
    lut16(3, 3, |at| vec![if at[0] == 0 { 0 } else { 0xFFFF }, half(at[1]), half(at[2])])
}

fn halving_profile() -> Vec<u8> {
    icc(b"abst", b"Lab ", b"Lab ", HALVE, Some(&halving_table()))
}

/// The issue's table: what the halving profile makes of the three patches of an sRGB document.
const MEASURED: [[i32; 3]; 3] = [[158, 81, 67], [72, 68, 136], [128, 128, 128]];

fn patch_levels(s: &Session) -> [Vec<i32>; 3] {
    [0, 1, 2].map(|i| levels(s, &format!("Patch {}", i + 1), i * 10 + 5))
}

#[test]
fn an_abstract_profile_applies_its_effect_and_keeps_the_document() {
    let (dir, path) = profile_file("abstract-keeps", &halving_profile());
    let mut s = patches(8);
    let (tag, before) = (doc(&s).icc_profile.clone(), layers(&s));
    assert!(tag.is_some());
    let r = s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    assert_eq!(
        (r["converted"].as_bool(), r["mode"].as_str(), r["effect"].as_str(), r["profile"].as_str()),
        (Some(true), Some("Rgb"), Some("abstract"), Some(HALVE)),
        "{r}"
    );
    // Black Point Compensation is on by default but this route does not apply it: the reply says so.
    assert_eq!(r["bpc"].as_bool(), Some(false), "{r}");
    let d = doc(&s);
    assert_eq!((d.mode, d.depth), (ColorMode::Rgb, SampleType::U8), "not a Lab document");
    assert_eq!(d.icc_profile, tag, "the document keeps its own profile, byte for byte");
    assert_eq!(layers(&s), before, "the same layers, names, bounds and visibility");
    // The effect reached every layer, the hidden one and the fill layer's colour too: orange
    // lost half its colourfulness and kept its lightness.
    let was = [255, 128, 0];
    for got in [levels(&s, "Hidden", 5), fill_levels(&s)] {
        assert!(got[0] < was[0] - 20 && got[2] > was[2] + 60, "less colourful: {got:?}");
    }
    assert!(near(&levels(&s, "Hidden", 5), &fill_levels(&s)), "pixels and model colours alike");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_halving_profile_gives_the_measured_values() {
    let (dir, path) = profile_file("abstract-values", &halving_profile());
    // Relative Colorimetric, Black Point Compensation on, Use Dither off, as measured.
    let mut s = patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path, "intent": "relative", "bpc": true, "dither": false})).unwrap();
    for (i, (got, measured)) in patch_levels(&s).iter().zip(MEASURED).enumerate() {
        assert!(near(got, &measured), "patch {}: {got:?}, measured {measured:?} (from {:?})", i + 1, PATCHES[i]);
    }
    // Neutral greys stay as they are, black and white included.
    assert_eq!(levels(&s, "Background", 5), [255, 255, 255]);
    for grey in [0u8, 1, 17, 64, 128, 200, 254, 255] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": format!("#{grey:02x}{grey:02x}{grey:02x}")})).unwrap();
        s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
        s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
        let got = levels(&s, &doc(&s).layers[0].name.clone(), 4);
        assert_eq!(got, [i32::from(grey); 3], "grey {grey}");
    }
    // An untagged document is taken in the RGB working space (sRGB by default): the same values,
    // and it stays untagged.
    let mut s = patches(8);
    s.execute("edit.assignProfile", json!({"profile": "none"})).unwrap();
    assert!(doc(&s).icc_profile.is_none());
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    assert!(doc(&s).icc_profile.is_none(), "still untagged");
    for (got, measured) in patch_levels(&s).iter().zip(MEASURED) {
        assert!(near(got, &measured), "{got:?}, measured {measured:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The effect is applied in the document's own profile: in Adobe RGB (1998) the same levels are
/// other colours, so they come out as other levels than in sRGB, and the profile stays.
#[test]
fn the_effect_runs_in_the_documents_own_profile() {
    let (dir, path) = profile_file("abstract-own", &halving_profile());
    let mut s = patches(8);
    s.execute("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    let tag = doc(&s).icc_profile.clone();
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    assert_eq!((doc(&s).mode, &doc(&s).icc_profile), (ColorMode::Rgb, &tag));
    let got = patch_levels(&s);
    assert!(!near(&got[0], &MEASURED[0]), "not the sRGB result: {:?}", got[0]);
    assert!(got[0][0] < 200 && got[0][1] > 30 && got[0][2] > 30, "less colourful: {:?}", got[0]);
    assert_eq!(got[2], [128, 128, 128], "grey stays");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn no_document_is_tagged_with_an_abstract_profile() {
    let bytes = halving_profile();
    let (dir, path) = profile_file("abstract-tag", &bytes);
    for dither in [false, true] {
        for flatten in [false, true] {
            let mut s = patches(8);
            let (tag, entries) = (doc(&s).icc_profile.clone(), s.active().unwrap().history.entries().len());
            let r = s.execute("edit.convertToProfile", json!({"profile": path, "dither": dither, "flatten": flatten})).unwrap();
            assert_eq!((r["mode"].as_str(), r["effect"].as_str()), (Some("Rgb"), Some("abstract")), "dither {dither}: {r}");
            let d = doc(&s);
            assert_eq!(d.mode, ColorMode::Rgb, "dither {dither}, flatten {flatten}");
            assert_eq!(d.icc_profile, tag, "dither {dither}, flatten {flatten}: still sRGB");
            assert_ne!(d.icc_profile.as_deref().map(Vec::as_slice), Some(bytes.as_slice()));
            assert_eq!(s.active().unwrap().history.entries().len(), entries + 1, "one state");
            // With Use Dither on the values were not measured: they stay within a level of the others.
            let name = if flatten { doc(&s).layers[0].name.clone() } else { String::new() };
            for (i, measured) in MEASURED.into_iter().enumerate() {
                let layer = if flatten { name.clone() } else { format!("Patch {}", i + 1) };
                for x in 0..10 {
                    let got = levels(&s, &layer, i as i32 * 10 + x);
                    assert!(near(&got, &measured), "dither {dither}, flatten {flatten}, patch {}: {got:?}, measured {measured:?}", i + 1);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_history_state_and_undo_bring_the_old_pixels_back() {
    let (dir, path) = profile_file("abstract-history", &halving_profile());
    let mut s = patches(8);
    let before: State = state(&s);
    let fill = fill_levels(&s);
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let history = s.active().unwrap().history.entries();
    assert_eq!(history.len(), before.0 + 1, "one state");
    assert_eq!(history.last().map(String::as_str), Some("Convert to Profile"));
    assert_ne!(photocraft_compose::flatten(doc(&s)).px.to_vec(), before.6);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(photocraft_compose::flatten(doc(&s)).px.to_vec(), before.6, "the old pixels");
    assert_eq!(patch_levels(&s), PATCHES.map(|p| p.map(i32::from).to_vec()));
    assert_eq!(fill_levels(&s), fill);
    assert_eq!(doc(&s).icc_profile, before.5);
    s.execute("edit.redo", json!({})).unwrap();
    assert!(near(&patch_levels(&s)[0], &MEASURED[0]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn flatten_gives_one_background_with_the_same_colours() {
    let (dir, path) = profile_file("abstract-flatten", &halving_profile());
    let mut layered = patches(8);
    layered.execute("edit.convertToProfile", json!({"profile": path, "flatten": false})).unwrap();
    assert_eq!(doc(&layered).layers.len(), 6);
    let mut s = patches(8);
    let tag = doc(&s).icc_profile.clone();
    s.execute("edit.convertToProfile", json!({"profile": path, "flatten": true})).unwrap();
    let d = doc(&s);
    assert_eq!((d.layers.len(), d.background().is_some(), d.mode, &d.icc_profile), (1, true, ColorMode::Rgb, &tag));
    let name = d.layers[0].name.clone();
    for (i, measured) in MEASURED.into_iter().enumerate() {
        let got = levels(&s, &name, i as i32 * 10 + 5);
        assert!(near(&got, &measured), "patch {}: {got:?}, measured {measured:?}", i + 1);
        assert_eq!(got, patch_levels(&layered)[i], "the same values as with Flatten off");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The documents whose values the issue did not measure, and the profiles this route cannot
/// apply, are refused with an error that says so, and the document stays as it was.
#[test]
fn unsupported_documents_are_refused_unchanged() {
    let refused = |s: &mut Session, profile: &[u8], expect: &str, case: &str| {
        let (dir, path) = profile_file("abstract-refused", profile);
        let before = state(s);
        for params in [json!({"profile": path}), json!({"profile": path, "flatten": true}), json!({"profile": path, "dither": true})] {
            let err = s.execute("edit.convertToProfile", params).expect_err(case).to_string();
            assert!(err.contains("abstract profile `") && err.contains(expect), "{case}: {err}");
            assert_eq!(state(s), before, "{case}: unchanged");
        }
        // Also before a floating selection would drop.
        assert!(crate::color_cmds::admit_profile_command(s, "edit.convertToProfile", &json!({"profile": path})).is_err(), "{case}");
        let _ = std::fs::remove_dir_all(dir);
    };
    let halve = halving_profile();
    for depth in [16, 32] {
        refused(&mut patches(depth), &halve, &format!("8-bit RGB documents only for now (this one is {depth}-bit RGB)"), &format!("{depth}-bit RGB"));
    }
    for (mode, name) in [("cmyk", "CMYK"), ("lab", "Lab"), ("grayscale", "Grayscale")] {
        for depth in [8, 16] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "mode": mode, "background": "#c81e1e"})).unwrap();
            refused(&mut s, &halve, &format!("this one is {depth}-bit {name}"), &format!("{depth}-bit {mode}"));
        }
    }
    for (commands, mode) in [
        (vec!["image.mode.indexedColor"], ColorMode::Indexed),
        (vec!["image.mode.grayscale", "image.mode.duotone"], ColorMode::Duotone),
        (vec!["image.mode.multichannel"], ColorMode::Multichannel),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "#c81e1e"})).unwrap();
        for command in commands {
            s.execute(command, json!({})).unwrap();
        }
        assert_eq!(doc(&s).mode, mode);
        refused(&mut s, &halve, &format!("this one is 8-bit {mode:?}"), &format!("{mode:?}"));
    }
    // Profiles: an abstract profile in XYZ, and one without a table.
    refused(
        &mut patches(8),
        &icc(b"abst", b"XYZ ", b"XYZ ", "In XYZ", Some(&identity(3))),
        "only abstract profiles from Lab to Lab",
        "an XYZ abstract profile",
    );
    refused(
        &mut patches(8),
        &icc(b"abst", b"Lab ", b"XYZ ", "Lab to XYZ", Some(&identity(3))),
        "only abstract profiles from Lab to Lab",
        "a Lab to XYZ abstract profile",
    );
    refused(&mut patches(8), &icc(b"abst", b"Lab ", b"Lab ", "No table", None), "it has no AToB table", "no AToB table");
    // The same document converts with the profile that fits.
    let (dir, path) = profile_file("abstract-fits", &halve);
    let mut s = patches(8);
    assert!(crate::color_cmds::admit_profile_command(&s, "edit.convertToProfile", &json!({"profile": path})).is_ok());
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn junk_abstract_profiles_are_errors_not_panics() {
    let good = halving_profile();
    let mut files: Vec<Vec<u8>> = [0, 4, 24, 127, 128, 132, 140, 180, 300, 340, 400].iter().filter_map(|n| good.get(..*n).map(<[u8]>::to_vec)).collect();
    files.push(good[..good.len() - 1].to_vec());
    // Tables with other channel counts than Lab's three, and odd grid sizes.
    files.push(icc(b"abst", b"Lab ", b"Lab ", "Four in", Some(&identity(4))));
    files.push(icc(b"abst", b"Lab ", b"Lab ", "One out", Some(&lut16(3, 1, |_| vec![0x8000]))));
    files.push(icc(b"abst", b"RGB ", b"Lab ", "From RGB", Some(&identity(3))));
    for grid in [0, 1, 255] {
        let mut table = halving_table();
        table[10] = grid;
        files.push(icc(b"abst", b"Lab ", b"Lab ", "Odd grid", Some(&table)));
    }
    for (i, bytes) in files.iter().enumerate() {
        let (dir, path) = profile_file("abstract-junk", bytes);
        for params in [json!({"profile": path}), json!({"profile": path, "dither": true, "intent": "absolute", "bpc": false})] {
            let mut s = patches(8);
            let before = state(&s);
            if s.execute("edit.convertToProfile", params).is_err() {
                assert_eq!(state(&s), before, "file {i}: unchanged");
            } else {
                assert_eq!((doc(&s).mode, &doc(&s).icc_profile), (before.2, &before.5), "file {i}: mode and profile stay");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// As for a device link: an abstract profile is refused while a Smart Object would lose its effect
/// on the next render, and runs once Rasterize Smart Objects turns the object into pixels.
#[test]
fn an_abstract_profile_is_refused_while_a_smart_object_would_lose_it() {
    let (dir, path) = profile_file("abstract-smart", &halving_profile());
    let mut s = patches_with_smart_object();
    let before = state(&s);
    let err = s.execute("edit.convertToProfile", json!({"profile": path})).expect_err("refused").to_string();
    assert!(err.contains("abstract profile `") && err.contains("Smart Object `Patch 1`"), "{err}");
    assert_eq!(state(&s), before, "nothing changes, no history state");
    s.execute("edit.convertToProfile", json!({"profile": path, "rasterizePlaced": true})).unwrap();
    assert!(near(&levels(&s, "Patch 1", 5), &MEASURED[0]), "{:?}", levels(&s, "Patch 1", 5));
    let _ = std::fs::remove_dir_all(dir);
}

/// A table in the perceptual slot only, or in the saturation slot only, is still the profile's
/// table when another intent asks for it, as the doc comment of `lut_for` says.
#[test]
fn an_intent_without_its_own_table_uses_the_first_one_there_is() {
    for (slot, intent) in [(b"A2B1", "perceptual"), (b"A2B2", "relative"), (b"A2B2", "perceptual")] {
        let mut bytes = halving_profile();
        // The tag directory comes before the tag data, so the first match is the directory entry.
        let at = bytes.windows(4).position(|w| w == b"A2B0").expect("table tag");
        bytes[at..at + 4].copy_from_slice(slot);
        let (dir, path) = profile_file("abstract-slot", &bytes);
        let mut s = patches(8);
        s.execute("edit.convertToProfile", json!({"profile": path, "intent": intent})).unwrap();
        for (got, measured) in patch_levels(&s).iter().zip(MEASURED) {
            assert!(near(got, &measured), "{} with {intent}: {got:?}, measured {measured:?}", String::from_utf8_lossy(slot));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// An embedded profile that cannot be read would be replaced by the ordinary conversion. The
/// abstract route cannot replace it (the document keeps its profile), so it refuses.
#[test]
fn a_document_whose_own_profile_is_unreadable_is_refused_unchanged() {
    let (dir, path) = profile_file("abstract-broken-tag", &halving_profile());
    let mut s = patches(8);
    s.edit("break the tag", |doc, _| {
        doc.icc_profile = Some(Arc::new(b"not an icc profile".to_vec()));
        Ok(())
    })
    .unwrap();
    let before = state(&s);
    let err = s.execute("edit.convertToProfile", json!({"profile": path})).expect_err("refused").to_string();
    assert!(err.contains("abstract profile `") && err.contains("own profile cannot be read"), "{err}");
    assert_eq!(state(&s), before, "unchanged");
    assert!(crate::color_cmds::admit_profile_command(&s, "edit.convertToProfile", &json!({"profile": path})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// A readable profile of another colour mode on the document (a CMYK tag on an RGB document) cannot describe its pixels
/// either: refused, as an unreadable one is.
#[test]
fn a_document_tagged_with_another_mode_is_refused_unchanged() {
    let (dir, path) = profile_file("abstract-wrong-mode", &halving_profile());
    let mut s = patches(8);
    s.edit("cmyk tag", |doc, _| {
        doc.icc_profile = Some(Arc::new(Builtin::CoatedCmyk.profile().to_bytes().to_vec()));
        Ok(())
    })
    .unwrap();
    let before = state(&s);
    let err = s.execute("edit.convertToProfile", json!({"profile": path})).expect_err("refused").to_string();
    assert!(err.contains("abstract profile `") && err.contains("does not fit its colour mode"), "{err}");
    assert_eq!(state(&s), before, "unchanged");
    let _ = std::fs::remove_dir_all(dir);
}

/// A flat colour that the effect moves to between two levels: without Use Dither every pixel gets
/// the same level; with it, the rounding error is spread, so the levels differ from pixel to pixel
/// and stay within a level of the plain result, also on average. Colours are tried until one lands between levels.
#[test]
fn use_dither_spreads_a_value_between_two_levels() {
    let (dir, path) = profile_file("abstract-dither", &halving_profile());
    let row = |s: &Session, name: &str| -> Vec<Vec<i32>> { (0..32).map(|x| levels(s, name, x)).collect() };
    let mut varied = false;
    for colour in ["#ff8000", "#3c78d2", "#c81e1e", "#50b478", "#a03c8c", "#e6d21e"] {
        let mut plain: Option<Vec<i32>> = None;
        for dither in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 32, "height": 32, "background": colour})).unwrap();
            s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
            s.execute("edit.convertToProfile", json!({"profile": path, "dither": dither})).unwrap();
            let name = doc(&s).layers[0].name.clone();
            let pixels = row(&s, &name);
            if dither {
                varied |= pixels.iter().any(|p| p != &pixels[0]);
                let plain = plain.as_ref().unwrap();
                assert!(near(&pixels[0], plain), "{colour}: within a level of the plain result");
                for channel in 0..3 {
                    let mean = pixels.iter().map(|p| f64::from(p[channel])).sum::<f64>() / pixels.len() as f64;
                    assert!((mean - f64::from(plain[channel])).abs() <= 1.0, "{colour}: the row stays within a level of the plain value on average");
                }
            } else {
                assert!(pixels.iter().all(|p| p == &pixels[0]), "{colour}: flat without dither");
                plain = Some(pixels[0].clone());
            }
        }
    }
    assert!(varied, "Use Dither changed no pixel of any colour: the dithered route was not taken");
    let _ = std::fs::remove_dir_all(dir);
}

/// A document profile that can go to Lab but not back (an input-only profile, with no BToA table)
/// is refused while the selection is still floating, not after it was committed.
#[test]
fn a_document_profile_without_a_way_back_is_refused_before_anything_changes() {
    let (dir, path) = profile_file("abstract-one-way", &halving_profile());
    let mut s = patches(8);
    let input_only = icc(b"scnr", b"RGB ", b"XYZ ", "Input only", Some(&identity(3)));
    s.edit("input-only profile", |doc, _| {
        doc.icc_profile = Some(Arc::new(input_only));
        Ok(())
    })
    .unwrap();
    assert!(embedded_profile(doc(&s)).is_some(), "the profile itself is readable");
    let before = state(&s);
    for params in [json!({"profile": path}), json!({"profile": path, "flatten": true})] {
        s.execute("edit.convertToProfile", params.clone()).expect_err("no way back from Lab");
        assert!(crate::color_cmds::admit_profile_command(&s, "edit.convertToProfile", &params).is_err(), "refused at admission too");
        assert_eq!(state(&s), before, "unchanged");
    }
    let _ = std::fs::remove_dir_all(dir);
}
