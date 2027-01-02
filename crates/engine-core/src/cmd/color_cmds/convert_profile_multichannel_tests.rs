//! #27660: Convert to Profile to an n-colour output profile gives a flattened Multichannel
//! document tagged with the profile, one spot channel per colorant. The profile is generated
//! here as the issue describes the measured one: ICC v2.1, `5CLR` to Lab, 16-bit lookup tables
//! with two grid points per input and straight curves. Lab to device: every ink = 1 - L; device
//! to Lab: L = 1 - (sum of the inks) / 5, a and b neutral; all intents share the tables.

use super::*;

/// What [`profile`] writes.
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub class: &'static [u8; 4],
    pub colorants: u8,
    pub a2b: bool,
    pub b2a: bool,
    /// A `clrt` colorant table naming the inks.
    pub ink_names: bool,
    /// Lab to device gives ink `i` the value `(i + 1) / (colorants + 1)` of the full range, so each ink differs.
    pub distinct_inks: bool,
}

pub(crate) const FIVE: Spec = Spec { class: b"prtr", colorants: 5, a2b: true, b2a: true, ink_names: false, distinct_inks: false };

/// A `mft2` (lut16) tag: two grid points per input, straight two-entry curves, identity matrix.
/// `node` gives the outputs at a grid node, from each input's grid position (0 or 1).
pub(crate) fn lut16(inputs: u8, outputs: u8, node: impl Fn(&[u8]) -> Vec<u16>) -> Vec<u8> {
    let mut t = b"mft2\0\0\0\0".to_vec();
    t.extend([inputs, outputs, 2, 0]);
    for i in 0..9 {
        t.extend(if i % 4 == 0 { 0x0001_0000u32 } else { 0 }.to_be_bytes());
    }
    t.extend([0, 2, 0, 2]);
    let straight = |t: &mut Vec<u8>, n: u8| (0..n).for_each(|_| t.extend([0, 0, 0xFF, 0xFF]));
    straight(&mut t, inputs);
    // The first input varies slowest.
    for index in 0..1u32 << inputs {
        let at: Vec<u8> = (0..inputs).map(|i| ((index >> (inputs - 1 - i)) & 1) as u8).collect();
        let out = node(&at);
        assert_eq!(out.len(), usize::from(outputs));
        out.iter().for_each(|v| t.extend(v.to_be_bytes()));
    }
    straight(&mut t, outputs);
    t
}

/// The ICC bytes of a test profile with `spec.colorants` inks, written by hand (no third-party file).
pub(crate) fn profile(spec: Spec, description: &str) -> Vec<u8> {
    let n = spec.colorants;
    let xyz_d50 = [0x0000_F6D6u32, 0x0001_0000, 0x0000_D32D];
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend((description.len() as u32 + 1).to_be_bytes());
    desc.extend(description.as_bytes());
    desc.extend([0u8; 1 + 4 + 4 + 2 + 1 + 67]);
    let mut cprt = b"text\0\0\0\0".to_vec();
    cprt.extend(b"No copyright, test data\0");
    let mut wtpt = b"XYZ \0\0\0\0".to_vec();
    xyz_d50.iter().for_each(|v| wtpt.extend(v.to_be_bytes()));
    // Device to Lab: L = 1 - (sum of the inks) / n (lut16 Lab: 0xFF00 is L* 100, 0x8000 is neutral).
    let a2b = lut16(n, 3, |inks| {
        let sum: u32 = inks.iter().map(|i| u32::from(*i)).sum();
        vec![(f64::from(0xFF00u16) * (1.0 - f64::from(sum) / f64::from(n))).round() as u16, 0x8000, 0x8000]
    });
    // Lab to device: every ink = 1 - L, whatever a and b are; with `distinct_inks`, ink i is (i + 1) / (n + 1) of that at the dark grid point.
    let b2a = lut16(3, n, |lab| {
        let dark = lab[0] == 0;
        (0..n)
            .map(|i| {
                if !dark {
                    0
                } else if spec.distinct_inks {
                    (0xFFFFu32 * (u32::from(i) + 1) / (u32::from(n) + 1)) as u16
                } else {
                    0xFFFF
                }
            })
            .collect()
    });
    let mut clrt = b"clrt\0\0\0\0".to_vec();
    clrt.extend(u32::from(n).to_be_bytes());
    for i in 0..n {
        let mut name = [0u8; 32];
        let text = format!("Ink {}", i + 1);
        name[..text.len()].copy_from_slice(text.as_bytes());
        clrt.extend(name);
        clrt.extend([0x80, 0, 0x80, 0, 0x80, 0]);
    }
    let mut tags: Vec<(&[u8; 4], &[u8])> = vec![(b"desc", &desc), (b"cprt", &cprt), (b"wtpt", &wtpt)];
    if spec.a2b {
        tags.extend([(b"A2B0", a2b.as_slice()), (b"A2B1", &a2b), (b"A2B2", &a2b)]);
    }
    if spec.b2a {
        tags.extend([(b"B2A0", b2a.as_slice()), (b"B2A1", &b2a), (b"B2A2", &b2a)]);
    }
    if spec.ink_names {
        tags.push((b"clrt", &clrt));
    }
    let mut out = vec![0u8; 128];
    out[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
    out[12..16].copy_from_slice(spec.class);
    out[16..20].copy_from_slice(format!("{n:X}CLR").as_bytes());
    out[20..24].copy_from_slice(b"Lab ");
    out[36..40].copy_from_slice(b"acsp");
    out[64..68].copy_from_slice(&1u32.to_be_bytes());
    for (i, v) in xyz_d50.iter().enumerate() {
        out[68 + i * 4..72 + i * 4].copy_from_slice(&v.to_be_bytes());
    }
    out.extend((tags.len() as u32).to_be_bytes());
    // Tags with the same data share one copy, as the three intents do in the measured profile.
    let mut data: Vec<u8> = Vec::new();
    let mut placed: Vec<(*const u8, u32)> = Vec::new();
    let base = 132 + tags.len() * 12;
    for (sig, bytes) in &tags {
        let offset = match placed.iter().find(|(p, _)| *p == bytes.as_ptr()) {
            Some((_, offset)) => *offset,
            None => {
                let offset = (base + data.len()) as u32;
                data.extend(*bytes);
                data.resize(data.len().next_multiple_of(4), 0);
                placed.push((bytes.as_ptr(), offset));
                offset
            }
        };
        out.extend(*sig);
        out.extend(offset.to_be_bytes());
        out.extend((bytes.len() as u32).to_be_bytes());
    }
    out.extend(data);
    let size = out.len() as u32;
    out[..4].copy_from_slice(&size.to_be_bytes());
    out
}

pub(crate) fn five_colour_profile() -> Vec<u8> {
    profile(FIVE, "PhotoCraft test 5CLR")
}

/// A folder of this test's own, with `bytes` in it as an `.icc` file: (folder, file path).
fn profile_file(tag: &str, bytes: &[u8]) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("pc-27660-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.icc");
    std::fs::write(&path, bytes).unwrap();
    (dir, path.to_string_lossy().into_owned())
}

/// The three source colours of the issue's table, as sRGB levels.
const PATCHES: [[u8; 3]; 3] = [[200, 30, 30], [30, 60, 200], [128, 128, 128]];

/// A 30×10 sRGB document of `depth` bits: a white Background, one layer per patch (each 10 px
/// wide) and a hidden green layer over everything.
fn three_patches(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30, "height": 10, "depth": depth})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    for (i, rgb) in PATCHES.iter().enumerate() {
        s.execute("layer.new.layer", json!({"name": format!("Patch {}", i + 1)})).unwrap();
        s.edit("patch", |doc, active| {
            let mut area = doc.bounds();
            area.x0 = i as i32 * 10;
            area.x1 = area.x0 + 10;
            let px = [f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, 1.0];
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(area, &px);
            Ok(())
        })
        .unwrap();
    }
    s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap();
    s.edit("hidden", |doc, active| {
        let bounds = doc.bounds();
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.surface_mut().unwrap().fill_rect(bounds, &[0.0, 1.0, 0.0, 1.0]);
        layer.visible = false;
        Ok(())
    })
    .unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// History length, mode, depth, layer count, channel count, embedded profile and composite pixels.
type State = (usize, ColorMode, SampleType, usize, usize, Option<Arc<Vec<u8>>>, Vec<[f32; 4]>);

/// What a refused conversion must leave alone.
fn state(s: &Session) -> State {
    let st = s.active().unwrap();
    let d = &st.doc;
    (st.history.entries().len(), d.mode, d.depth, d.layers.len(), d.channels.len(), d.icc_profile.clone(), photocraft_compose::flatten(d).px.to_vec())
}

/// Channel `i`'s value at pixel `x` as the reference application shows it: 0 = full ink, 255 = no ink.
fn shown(s: &Session, i: usize, x: i32) -> i32 {
    255 - (doc(s).channels[i].surface.pixel(x, 5)[0] * 255.0).round() as i32
}

#[test]
fn a_five_colour_profile_gives_a_multichannel_document_with_five_colorant_channels() {
    let bytes = five_colour_profile();
    let (dir, path) = profile_file("channels", &bytes);
    let mut s = three_patches(8);
    let r = s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    assert_eq!((r["mode"].as_str(), r["converted"].as_bool()), (Some("Multichannel"), Some(true)), "{r}");
    assert_eq!(r["profile"], "PhotoCraft test 5CLR");
    assert_eq!(r["channels"], json!(["Colorant 1", "Colorant 2", "Colorant 3", "Colorant 4", "Colorant 5"]));
    let d = doc(&s);
    assert_eq!((d.mode, d.depth), (ColorMode::Multichannel, SampleType::U8));
    let names: Vec<&str> = d.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Colorant 1", "Colorant 2", "Colorant 3", "Colorant 4", "Colorant 5"]);
    assert!(d.channels.iter().all(|c| c.spot.is_some()), "every colorant is a spot channel");
    assert!(d.channels.iter().all(|c| c.surface.format() == PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false)));
    assert_eq!(d.icc_profile.as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "tagged with the profile, byte for byte");
    // The image is its channels, above the empty, locked Background row.
    assert_eq!(d.layers.len(), 1);
    assert!(d.background().is_some() && d.is_multichannel_inks_only());
    // Every ink is shown and active, as after Image › Mode › Multichannel.
    let view = &s.active().unwrap().channel_view;
    assert!((0..5).all(|i| view.alpha_visible.get(i).copied().unwrap_or(false)) && view.all_inks, "{view:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn it_flattens_with_flatten_off_and_on_and_asks_nothing() {
    let (dir, path) = profile_file("flatten", &five_colour_profile());
    let mut results = Vec::new();
    for flatten in [json!({}), json!({"flatten": false}), json!({"flatten": true})] {
        let mut s = three_patches(8);
        assert_eq!(doc(&s).layers.len(), 5);
        let mut p = flatten.clone();
        p["profile"] = json!(path);
        assert!(!convert_profile_needs_adjustment_warning(&s, &p).unwrap(), "no alert asks about it");
        let r = s.execute("edit.convertToProfile", p).unwrap();
        assert!(r.get("warnings").is_none(), "{r}");
        assert_eq!(doc(&s).layers.len(), 1, "{flatten}");
        // The hidden layer is not part of the flattened image: the first patch is not green.
        results.push((0..5).map(|i| doc(&s).channels[i].surface.read_region(doc(&s).bounds())).collect::<Vec<_>>());
    }
    assert!(results.windows(2).all(|w| w[0] == w[1]), "Flatten changes nothing");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_test_profile_gives_the_measured_inks() {
    let (dir, path) = profile_file("values", &five_colour_profile());
    let mut s = three_patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path, "intent": "relative", "bpc": true})).unwrap();
    // The issue's table (Relative Colorimetric, Black Point Compensation on, Use Dither off).
    for (patch, measured) in [112, 81, 136].into_iter().enumerate() {
        for ink in 0..5 {
            let got = shown(&s, ink, patch as i32 * 10 + 5);
            assert!((got - measured).abs() <= 1, "patch {patch}, Colorant {}: {got}, measured {measured}", ink + 1);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Channel `i` is ink `i` of the profile: with a profile that gives each ink its own share of the darkness,
/// the channels come out in that order, each with its own value.
#[test]
fn each_channel_holds_its_own_ink_in_the_profile_order() {
    let (dir, path) = profile_file("order", &profile(Spec { distinct_inks: true, ..FIVE }, "PhotoCraft test 5CLR, distinct inks"));
    let mut s = three_patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path, "intent": "relative", "bpc": true})).unwrap();
    for patch in 0..3 {
        let x = patch * 10 + 5;
        // Ink amount as shown: 255 minus the channel's value; ink `i` is `(i + 1) / 5` of the last ink.
        let amount: Vec<i32> = (0..5).map(|ink| 255 - shown(&s, ink, x)).collect();
        assert!(amount.windows(2).all(|w| w[0] < w[1]), "patch {patch}: more ink in each later channel, {amount:?}");
        for (i, a) in amount.iter().enumerate() {
            let expected = f64::from(amount[4]) * (i as f64 + 1.0) / 5.0;
            assert!((f64::from(*a) - expected).abs() <= 2.0, "patch {patch}, Colorant {}: {a}, expected about {expected:.1}, {amount:?}", i + 1);
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// An untagged document is taken in the RGB working space (sRGB by default), so it gives the same inks.
#[test]
fn an_untagged_document_converts_from_the_working_space() {
    let (dir, path) = profile_file("untagged", &five_colour_profile());
    let mut s = three_patches(8);
    s.execute("edit.assignProfile", json!({"profile": "none"})).unwrap();
    assert!(doc(&s).icc_profile.is_none());
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    for (patch, measured) in [112, 81, 136].into_iter().enumerate() {
        let got = shown(&s, 0, patch as i32 * 10 + 5);
        assert!((got - measured).abs() <= 1, "patch {patch}: {got}, measured {measured}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_convert_to_profile_state_and_undo_restores_mode_layers_and_profile() {
    let (dir, path) = profile_file("undo", &five_colour_profile());
    let mut s = three_patches(8);
    let before = state(&s);
    let view_before = s.active().unwrap().channel_view.clone();
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let entries = s.active().unwrap().history.entries();
    assert_eq!(entries.len(), before.0 + 1, "one state");
    assert_eq!(entries.last().map(String::as_str), Some("Convert to Profile"));
    let converted = state(&s);
    s.execute("edit.undo", json!({})).unwrap();
    let undone = state(&s);
    assert_eq!((undone.1, undone.2, undone.3, undone.4), (ColorMode::Rgb, SampleType::U8, 5, 0), "mode, depth, layers, channels");
    assert_eq!(undone.5, before.5, "the sRGB tag is back");
    assert_eq!(undone.6, before.6, "the same pixels");
    assert_eq!(s.active().unwrap().channel_view.target, view_before.target, "the Channels view is back");
    s.execute("edit.redo", json!({})).unwrap();
    let redone = state(&s);
    assert_eq!((redone.1, redone.3, redone.4, &redone.5, &redone.6), (converted.1, converted.3, converted.4, &converted.5, &converted.6));
    assert!(s.active().unwrap().channel_view.all_inks, "redo shows every ink again");
    let _ = std::fs::remove_dir_all(dir);
}

/// The dialog's Preview runs this command and shows the document it gives, so this is its
/// engine half: the result is drawn through the profile's own colours (grey with this profile),
/// more ink darker.
#[test]
fn the_result_composites_as_grey() {
    let (dir, path) = profile_file("grey", &five_colour_profile());
    let mut s = three_patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let d = doc(&s);
    // Each ink's display colour is its solid through the profile's device-to-Lab table: L* 80, neutral.
    for c in &d.channels {
        let colour = c.spot.as_ref().unwrap().0;
        let [r, g, b] = [colour.c[0], colour.c[1], colour.c[2]];
        assert!((r - g).abs() < 0.01 && (g - b).abs() < 0.01, "neutral: {r} {g} {b}");
        assert!((0.7..0.85).contains(&g), "L* 80 is sRGB 0.78: {g}");
    }
    let buf = photocraft_compose::flatten(d);
    let at = |patch: usize| buf.px[5 * 30 + patch * 10 + 5];
    for patch in 0..3 {
        let [r, g, b, a] = at(patch);
        assert!((r - g).abs() < 0.01 && (g - b).abs() < 0.01 && a == 1.0, "patch {patch} is grey: {r} {g} {b} {a}");
    }
    // 81 < 112 < 136: the blue patch holds the most ink, the grey one the least.
    assert!(at(1)[0] < at(0)[0] && at(0)[0] < at(2)[0], "{:?} {:?} {:?}", at(0), at(1), at(2));
    let _ = std::fs::remove_dir_all(dir);
}

/// The document keeps working after the conversion: saved natively it keeps mode, inks and tag,
/// and Image › Mode › RGB converts it back.
#[test]
fn the_result_can_be_converted_back_to_rgb() {
    let bytes = five_colour_profile();
    let (dir, path) = profile_file("back", &bytes);
    let mut s = three_patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let shown_before = photocraft_compose::flatten(doc(&s)).px.to_vec();
    let saved = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    assert_eq!((reopened.mode, reopened.channels.len()), (ColorMode::Multichannel, 5));
    assert_eq!(reopened.icc_profile.as_deref().map(Vec::as_slice), Some(bytes.as_slice()));
    assert_eq!(photocraft_compose::flatten(&reopened).px.to_vec(), shown_before);
    s.execute("image.mode.rgb", json!({})).unwrap();
    let d = doc(&s);
    assert_eq!(d.mode, ColorMode::Rgb);
    assert!(d.channels.is_empty());
    assert!(d.icc_profile.is_none(), "the five-colour tag does not describe RGB pixels");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(doc(&s).icc_profile.as_deref().map(Vec::as_slice), Some(bytes.as_slice()));
    s.execute("edit.redo", json!({})).unwrap();
    let d = doc(&s);
    let after = photocraft_compose::flatten(d).px.to_vec();
    for (a, b) in after.iter().zip(&shown_before) {
        assert!((0..3).all(|c| (a[c] - b[c]).abs() <= 2.0 / 255.0), "{a:?} vs {b:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Only the n-colour tag goes when a Multichannel document leaves that mode: a tag that is not one
/// (here bytes that do not parse, as a PSD can carry) stays, as it did before #27660.
#[test]
fn leaving_multichannel_keeps_a_tag_that_is_not_an_n_colour_profile() {
    let junk = Arc::new(b"not an icc profile".to_vec());
    let mut s = three_patches(8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.edit("tag", |doc, _| {
        doc.icc_profile = Some(junk.clone());
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(doc(&s).icc_profile.as_deref(), Some(junk.as_ref()));
}

/// The status bar and Print name the tag of the result by its description, not "Invalid Multichannel profile":
/// it fits a Multichannel document with one ink per colorant, and nothing else.
#[test]
fn the_tag_fits_its_multichannel_document_and_no_other() {
    let (dir, path) = profile_file("fits", &five_colour_profile());
    let mut s = three_patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let tag = |s: &Session| crate::color_cmds::profile_from_bytes(doc(s).icc_profile.as_ref().unwrap()).unwrap();
    assert!(crate::color_cmds::profile_fits_document(doc(&s), &tag(&s)));
    s.edit("drop an ink", |doc, _| {
        doc.channels.pop();
        Ok(())
    })
    .unwrap();
    assert!(!crate::color_cmds::profile_fits_document(doc(&s), &tag(&s)), "four inks, five colorants");
    let rgb = crate::color_cmds::profile_from_bytes(&Arc::new(Builtin::Srgb.profile().to_bytes().to_vec())).unwrap();
    let mut plain = crate::session();
    plain.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    assert!(crate::color_cmds::profile_fits_document(doc(&plain), &rgb));
    assert!(!crate::color_cmds::profile_fits_document(doc(&plain), &tag(&s)), "an RGB document does not take an n-colour tag");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn installed_profiles_tell_n_colour_output_profiles_apart() {
    let (dir, _) = profile_file("list", &five_colour_profile());
    std::fs::write(dir.join("six.icc"), profile(Spec { colorants: 6, ..FIVE }, "A six-colour printer")).unwrap();
    // Not output profiles: a colour space profile with five colorants, and RGB and CMYK ones.
    std::fs::write(dir.join("space.icc"), profile(Spec { class: b"spac", ..FIVE }, "A five-colour space")).unwrap();
    std::fs::write(dir.join("rgb.icc"), Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
    std::fs::write(dir.join("cmyk.icc"), Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    let found = crate::installed_profiles::scan(std::slice::from_ref(&dir));
    assert_eq!(found.len(), 5);
    let n_colour: Vec<&str> = found.iter().filter(|p| p.is_n_colour_output()).map(|p| p.description.as_str()).collect();
    assert_eq!(n_colour, ["A six-colour printer", "PhotoCraft test 5CLR"], "by description, and nothing else");
    assert!(found.iter().filter(|p| p.is_n_colour_output()).all(|p| !p.is_destination()), "kept out of the other rows' lists");
    let _ = std::fs::remove_dir_all(dir);
}

/// Every case the issue marks as not measured is refused with an error that names it, and the
/// document stays as it was, with no history state.
#[test]
fn unsupported_documents_are_refused_unchanged() {
    let (dir, path) = profile_file("documents", &five_colour_profile());
    let convert = |s: &mut Session, extra: Value, expect: &str, case: &str| {
        let before = state(s);
        let mut p = extra;
        p["profile"] = json!(path);
        let err = s.execute("edit.convertToProfile", p).expect_err(case).to_string();
        assert!(err.contains("n-colour profile `PhotoCraft test 5CLR`") && err.contains(expect), "{case}: {err}");
        assert_eq!(state(s), before, "{case}: unchanged");
    };
    // Bit depths: only 8-bit is measured.
    for depth in [16, 32] {
        convert(&mut three_patches(depth), json!({}), "only 8-bit RGB documents", &format!("{depth}-bit RGB"));
    }
    for mode in ["cmyk", "lab", "grayscale"] {
        for depth in [8, 16] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "mode": mode, "background": "#c81e1e"})).unwrap();
            convert(&mut s, json!({}), "only 8-bit RGB documents", &format!("{depth}-bit {mode}"));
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
        convert(&mut s, json!({}), "only 8-bit RGB documents", &format!("{mode:?}"));
    }
    // A channel the document already has.
    let mut s = three_patches(8);
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    convert(&mut s, json!({}), "alpha or spot channels", "an alpha channel");
    let mut s = three_patches(8);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(doc(&s).quick_mask.is_some());
    convert(&mut s, json!({}), "Quick Mask", "a Quick Mask");
    // Use Dither.
    let mut s = three_patches(8);
    convert(&mut s, json!({"dither": true}), "Use Dither", "Use Dither");
    // The same document converts once nothing unmeasured is asked for.
    s.execute("edit.convertToProfile", json!({"profile": path, "dither": false})).unwrap();
    assert_eq!(doc(&s).mode, ColorMode::Multichannel);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unsupported_profiles_are_refused_unchanged() {
    let cases: [(&str, Spec, &str); 7] = [
        ("a colour space profile", Spec { class: b"spac", ..FIVE }, "only output profiles"),
        ("an input profile", Spec { class: b"scnr", ..FIVE }, "only output profiles"),
        ("no BToA table", Spec { b2a: false, ..FIVE }, "tables in both directions"),
        ("no AToB table", Spec { a2b: false, ..FIVE }, "tables in both directions"),
        ("six colorants", Spec { colorants: 6, ..FIVE }, "it has 6 colorants"),
        ("two colorants", Spec { colorants: 2, ..FIVE }, "it has 2 colorants"),
        ("ink names in the profile", Spec { ink_names: true, ..FIVE }, "ink names"),
    ];
    for (case, spec, expect) in cases {
        let (dir, path) = profile_file("profiles", &profile(spec, "Odd profile"));
        let mut s = three_patches(8);
        let before = state(&s);
        for params in [json!({"profile": path}), json!({"profile": path, "flatten": true})] {
            let err = s.execute("edit.convertToProfile", params).expect_err(case).to_string();
            assert!(err.contains("n-colour profile `Odd profile`") && err.contains(expect), "{case}: {err}");
            assert_eq!(state(&s), before, "{case}: unchanged");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A refusal comes before a floating selection is dropped, so it too leaves the document as it is.
#[test]
fn a_refused_conversion_keeps_a_floating_selection() {
    let (dir, path) = profile_file("floating", &five_colour_profile());
    let mut s = three_patches(8);
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    let before = state(&s);
    let err = s.execute("edit.convertToProfile", json!({"profile": path, "dither": true})).unwrap_err().to_string();
    assert!(err.contains("Use Dither"), "{err}");
    assert!(s.active().unwrap().floating.is_some(), "the refusal left the piece floating");
    assert_eq!(state(&s), before);
    // A document refusal and a profile refusal keep the piece floating too.
    let (odd_dir, odd) = profile_file("floating-six", &profile(Spec { colorants: 6, ..FIVE }, "Odd profile"));
    let mut deep = three_patches(16);
    deep.execute("select.all", json!({})).unwrap();
    deep.execute("select.float", json!({"dx": 1})).unwrap();
    for (s, profile, expect) in [(&mut deep, path.clone(), "only 8-bit RGB documents"), (&mut s, odd, "it has 6 colorants")] {
        let before = state(s);
        let err = s.execute("edit.convertToProfile", json!({"profile": profile})).unwrap_err().to_string();
        assert!(err.contains(expect), "{err}");
        assert!(s.active().unwrap().floating.is_some(), "{expect}: the piece stays floating");
        assert_eq!(state(s), before, "{expect}");
    }
    let _ = std::fs::remove_dir_all(odd_dir);
    let admit = |s: &Session, p: Value| crate::color_cmds::admit_profile_command(s, "edit.convertToProfile", &p);
    assert!(admit(&s, json!({"profile": path})).is_ok());
    // Params the command refuses itself are left to it.
    assert!(admit(&s, json!({"profile": path, "dither": 3})).is_ok());
    assert!(s.execute("edit.convertToProfile", json!({"profile": path, "dither": 3})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn junk_profiles_are_errors_not_panics() {
    let good = five_colour_profile();
    // Cut anywhere, the file is refused or converts; it never panics.
    let mut cuts: Vec<Vec<u8>> = [0, 4, 127, 128, 132, 140, 200, 216, 300, 400].iter().filter_map(|n| good.get(..*n).map(<[u8]>::to_vec)).collect();
    cuts.push(good[..good.len() - 1].to_vec());
    // A tag table that points past the file, and a tag count that isn't there.
    let mut wild = good.clone();
    wild[136..140].copy_from_slice(&u32::MAX.to_be_bytes());
    cuts.push(wild);
    let mut many = good.clone();
    many[128..132].copy_from_slice(&u32::MAX.to_be_bytes());
    cuts.push(many);
    for bytes in cuts {
        let (dir, path) = profile_file("junk", &bytes);
        let mut s = three_patches(8);
        let before = state(&s);
        if s.execute("edit.convertToProfile", json!({"profile": path})).is_err() {
            assert_eq!(state(&s), before, "{} bytes: unchanged", bytes.len());
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Opening a saved converted document again (policies on, a working RGB that is not the default) leaves its n-colour tag:
/// it is neither replaced by the working profile nor asked about as a missing profile. A tag that no longer fits the inks
/// is no RGB tag either, so it is left alone too.
#[test]
fn reopening_keeps_the_n_colour_tag_whatever_the_rgb_policy() {
    let (dir, path) = profile_file("reopen", &five_colour_profile());
    let mut s = three_patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let saved = photocraft_format::save_to_bytes(doc(&s), &Default::default()).unwrap();
    s.execute("edit.colorSettings", json!({"workingRgb": "adobe-rgb-compat", "policyRgb": "convert", "askOnMissing": true, "askOnMismatch": true})).unwrap();
    let mut reopened = photocraft_format::load_from_bytes(&saved).unwrap();
    let tag = reopened.icc_profile.clone();
    assert!(tag.is_some());
    assert!(s.color().open_question(&reopened).is_none());
    let report = s.color().open_policy(&mut reopened, false);
    assert_eq!(report["action"], "kept");
    assert!(report["embedded"].as_str().is_some_and(|name| name.contains("5CLR")), "{report}");
    assert_eq!((reopened.mode, reopened.icc_profile.clone()), (ColorMode::Multichannel, tag.clone()));
    reopened.channels.pop();
    assert!(s.color().open_question(&reopened).is_none(), "a tag that no longer fits is left alone");
    assert_eq!(s.color().open_policy(&mut reopened, false)["action"], "kept");
    assert_eq!(reopened.icc_profile, tag);
    let _ = std::fs::remove_dir_all(dir);
}
