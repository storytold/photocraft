//! #27657: Convert to Profile with a device link whose input and output are the document's mode
//! runs every colour through the link and nothing else. The document keeps its mode, its profile
//! and its layers. The links are generated here (ICC v2.1, one 16-bit table with two grid points
//! per input and straight curves, so every link is exact between its corners): one that swaps
//! red and blue, an identity CMYK link, and links the command refuses.

use craft_psd::atn::{self, AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Class, Descriptor, Id, ReferenceItem, UnicodeString, Value as D};
use photocraft_paint::tile::{b64_decode, b64_encode};

use super::convert_profile_multichannel_tests::lut16;
use super::*;
use crate::installed_profiles::{self, InstalledProfile, tests::with_user_dir};

/// The ICC bytes of a test profile, written by hand (no third-party file): a v2.1 header of
/// `class` with data space `space` and `connection` in the header's PCS field (for a device link
/// that is its output space), a description, and `table` as its `A2B0` tag when given.
pub(crate) fn icc(class: &[u8; 4], space: &[u8; 4], connection: &[u8; 4], description: &str, table: Option<&[u8]>) -> Vec<u8> {
    let xyz_d50 = [0x0000_F6D6u32, 0x0001_0000, 0x0000_D32D];
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend((description.len() as u32 + 1).to_be_bytes());
    desc.extend(description.as_bytes());
    desc.extend([0u8; 1 + 4 + 4 + 2 + 1 + 67]);
    let mut cprt = b"text\0\0\0\0".to_vec();
    cprt.extend(b"No copyright, test data\0");
    let mut wtpt = b"XYZ \0\0\0\0".to_vec();
    xyz_d50.iter().for_each(|v| wtpt.extend(v.to_be_bytes()));
    let mut tags: Vec<(&[u8; 4], &[u8])> = vec![(b"desc", &desc), (b"cprt", &cprt), (b"wtpt", &wtpt)];
    if let Some(table) = table {
        tags.push((b"A2B0", table));
    }
    let mut out = vec![0u8; 128];
    out[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
    out[12..16].copy_from_slice(class);
    out[16..20].copy_from_slice(space);
    out[20..24].copy_from_slice(connection);
    out[36..40].copy_from_slice(b"acsp");
    out[64..68].copy_from_slice(&1u32.to_be_bytes());
    for (i, v) in xyz_d50.iter().enumerate() {
        out[68 + i * 4..72 + i * 4].copy_from_slice(&v.to_be_bytes());
    }
    out.extend((tags.len() as u32).to_be_bytes());
    let mut data: Vec<u8> = Vec::new();
    let base = 132 + tags.len() * 12;
    for (sig, bytes) in &tags {
        out.extend(*sig);
        out.extend(((base + data.len()) as u32).to_be_bytes());
        out.extend((bytes.len() as u32).to_be_bytes());
        data.extend(*bytes);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    out.extend(data);
    let size = out.len() as u32;
    out[..4].copy_from_slice(&size.to_be_bytes());
    out
}

/// A table value for a grid position: 0 or full scale.
fn full(at: u8) -> u16 {
    if at == 0 { 0 } else { 0xFFFF }
}

/// A table that gives every input back.
pub(crate) fn identity(channels: u8) -> Vec<u8> {
    lut16(channels, channels, |at| at.iter().map(|v| full(*v)).collect())
}

const SWAP: &str = "Swap red and blue";
const CMYK_IDENTITY: &str = "CMYK identity";

/// RGB to RGB: red and blue change places.
fn swap_link() -> Vec<u8> {
    icc(b"link", b"RGB ", b"RGB ", SWAP, Some(&lut16(3, 3, |at| vec![full(at[2]), full(at[1]), full(at[0])])))
}

/// CMYK to CMYK: every ink stays.
fn cmyk_identity_link() -> Vec<u8> {
    icc(b"link", b"CMYK", b"CMYK", CMYK_IDENTITY, Some(&identity(4)))
}

/// RGB to CMYK: a link that would change the colour mode.
fn rgb_to_cmyk_link() -> Vec<u8> {
    icc(b"link", b"RGB ", b"CMYK", "RGB to CMYK", Some(&lut16(3, 4, |at| vec![full(1 - at[0]), full(1 - at[1]), full(1 - at[2]), 0])))
}

/// A folder of this test's own, with `bytes` in it as an `.icc` file: (folder, file path).
pub(crate) fn profile_file(tag: &str, bytes: &[u8]) -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("pc-27657-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.icc");
    std::fs::write(&path, bytes).unwrap();
    (dir, path.to_string_lossy().into_owned())
}

/// The three source colours of the issue's tables, as sRGB levels.
pub(crate) const PATCHES: [[u8; 3]; 3] = [[200, 30, 30], [30, 60, 200], [128, 128, 128]];
/// The colour of the hidden layer and of the hidden solid colour fill layer.
pub(crate) const ORANGE: [u8; 3] = [255, 128, 0];

/// A 30×10 sRGB document of `depth` bits: a white Background, "Patch 1" to "Patch 3" (each
/// holding one patch, 10 px wide, at its own place), a hidden layer "Hidden" filled with orange,
/// and a hidden orange solid colour fill layer "Fill", whose colour the model holds.
pub(crate) fn patches(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30, "height": 10, "depth": depth})).unwrap();
    s.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
    let unit = |rgb: [u8; 3]| [f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, 1.0];
    for (i, rgb) in PATCHES.into_iter().enumerate() {
        s.execute("layer.new.layer", json!({"name": format!("Patch {}", i + 1)})).unwrap();
        s.edit("patch", |doc, active| {
            let mut area = doc.bounds();
            area.x0 = i as i32 * 10;
            area.x1 = area.x0 + 10;
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(area, &unit(rgb));
            Ok(())
        })
        .unwrap();
    }
    s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap();
    s.edit("hidden", |doc, active| {
        let bounds = doc.bounds();
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.surface_mut().unwrap().fill_rect(bounds, &unit(ORANGE));
        layer.visible = false;
        Ok(())
    })
    .unwrap();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff8000"})).unwrap();
    s.edit("fill", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        layer.name = "Fill".into();
        layer.visible = false;
        Ok(())
    })
    .unwrap();
    s
}

pub(crate) fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn layer<'a>(s: &'a Session, name: &str) -> &'a Layer {
    doc(s).layers.iter().find(|l| l.name == name).unwrap_or_else(|| panic!("no layer `{name}`"))
}

/// The colour channels of layer `name` at pixel `x` of row 5, as 8-bit levels.
pub(crate) fn levels(s: &Session, name: &str, x: i32) -> Vec<i32> {
    let surface = layer(s, name).surface().unwrap();
    let n = surface.format().mode.color_channels();
    surface.pixel(x, 5).iter().take(n).map(|v| (v * 255.0).round() as i32).collect()
}

/// The colour of the solid colour fill layer, as 8-bit levels.
pub(crate) fn fill_levels(s: &Session) -> Vec<i32> {
    let LayerContent::Fill(Fill::Solid(colour)) = &layer(s, "Fill").content else { panic!("`Fill` is a solid colour fill layer") };
    colour.c.iter().take(colour.mode.color_channels()).map(|v| (v * 255.0).round() as i32).collect()
}

/// Name, pixel bounds and visibility of every layer, bottom to top.
pub(crate) fn layers(s: &Session) -> Vec<(String, Option<photocraft_geom::Rect>, bool)> {
    doc(s).layers.iter().map(|l| (l.name.clone(), l.surface().map(|surface| surface.content_bounds()), l.visible)).collect()
}

pub(crate) fn near(got: &[i32], want: &[i32]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1)
}

/// History length, dirty flag, mode, depth, layer count, embedded profile and composite pixels.
pub(crate) type State = (usize, bool, ColorMode, SampleType, usize, Option<Arc<Vec<u8>>>, Vec<[f32; 4]>);

/// What a refused conversion must leave alone.
pub(crate) fn state(s: &Session) -> State {
    let st = s.active().unwrap();
    let d = &st.doc;
    (st.history.entries().len(), st.is_dirty(), d.mode, d.depth, d.layers.len(), d.icc_profile.clone(), photocraft_compose::flatten(d).px.to_vec())
}

/// `patches(8)` converted to Coated FOGRA39, its first patch set to the inks of the issue's table.
fn cmyk_patches() -> Session {
    let mut s = patches(8);
    s.execute("edit.convertToProfile", json!({"profile": "coated-fogra39"})).unwrap();
    s.edit("inks", |doc, _| {
        let mut area = doc.bounds();
        area.x1 = 10;
        let layer = doc.layers.iter_mut().find(|l| l.name == "Patch 1").unwrap();
        layer.surface_mut().unwrap().fill_rect(area, &[0.145, 0.976, 0.953, 0.043, 1.0]);
        Ok(())
    })
    .unwrap();
    assert_eq!(doc(&s).mode, ColorMode::Cmyk);
    s
}

#[test]
fn a_same_mode_link_runs_every_colour_through_the_link_and_keeps_the_document() {
    let (dir, path) = profile_file("keeps", &swap_link());
    let mut s = patches(8);
    let (tag, before) = (doc(&s).icc_profile.clone(), layers(&s));
    assert!(tag.is_some() && before.len() == 6);
    let r = s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    assert_eq!(
        (r["converted"].as_bool(), r["mode"].as_str(), r["effect"].as_str(), r["profile"].as_str()),
        (Some(true), Some("Rgb"), Some("deviceLink"), Some(SWAP)),
        "{r}"
    );
    assert_eq!(r["bpc"], json!(false), "neither effect route applies Black Point Compensation: {r}");
    let d = doc(&s);
    assert_eq!((d.mode, d.depth), (ColorMode::Rgb, SampleType::U8));
    assert_eq!(d.icc_profile, tag, "the document keeps its own profile, byte for byte");
    assert_eq!(layers(&s), before, "the same layers, names, bounds and visibility");
    // Every layer went through the link, the hidden one and the fill layer's colour too.
    assert_eq!(levels(&s, "Hidden", 5), [0, 128, 255]);
    assert_eq!(fill_levels(&s), [0, 128, 255]);
    assert_eq!(levels(&s, "Background", 5), [255, 255, 255]);
    // Only the link: sRGB red read as blue, with no conversion to or from the document's profile.
    assert_eq!(levels(&s, "Patch 1", 5), [30, 30, 200]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_swap_link_and_the_identity_cmyk_link_give_the_measured_values() {
    // The issue's table (Relative Colorimetric, Black Point Compensation on, Use Dither off).
    let (dir, path) = profile_file("swap", &swap_link());
    let mut s = patches(8);
    s.execute("edit.convertToProfile", json!({"profile": path, "intent": "relative", "bpc": true, "dither": false})).unwrap();
    for (i, measured) in [[30, 30, 200], [200, 60, 30], [128, 128, 128]].into_iter().enumerate() {
        let got = levels(&s, &format!("Patch {}", i + 1), i as i32 * 10 + 5);
        assert!(near(&got, &measured), "patch {}: {got:?}, measured {measured:?}", i + 1);
    }
    let _ = std::fs::remove_dir_all(dir);

    let (dir, path) = profile_file("identity", &cmyk_identity_link());
    let mut s = cmyk_patches();
    let (tag, before) = (doc(&s).icc_profile.clone(), layers(&s));
    let inks = |s: &Session| [("Patch 1", 5), ("Patch 2", 15), ("Patch 3", 25), ("Hidden", 5), ("Background", 5)].map(|(name, x)| levels(s, name, x));
    let (inks_before, fill_before) = (inks(&s), fill_levels(&s));
    // 14.5, 97.6, 95.3 and 4.3 % as 8-bit levels.
    assert_eq!(inks_before[0], [37, 249, 243, 11]);
    let r = s.execute("edit.convertToProfile", json!({"profile": path, "intent": "relative", "bpc": true, "dither": false})).unwrap();
    assert_eq!((r["mode"].as_str(), r["effect"].as_str()), (Some("Cmyk"), Some("deviceLink")), "{r}");
    assert_eq!((doc(&s).mode, &doc(&s).icc_profile), (ColorMode::Cmyk, &tag), "still Coated FOGRA39");
    assert_eq!(layers(&s), before);
    for (got, want) in inks(&s).iter().zip(&inks_before) {
        assert!(near(got, want), "{got:?}, before {want:?}");
    }
    assert!(near(&fill_levels(&s), &fill_before));
    let _ = std::fs::remove_dir_all(dir);
}

/// A link that does not take the document's colours, or does not give them back, is refused with
/// the reason, and the document stays as it was, with no history state.
#[test]
fn a_link_for_another_mode_is_refused_and_changes_nothing() {
    let refused = |s: &mut Session, link: &[u8], expect: &str, case: &str| {
        let (dir, path) = profile_file("refused", link);
        let before = state(s);
        for params in [json!({"profile": path}), json!({"profile": path, "flatten": true}), json!({"profile": path, "dither": true})] {
            let err = s.execute("edit.convertToProfile", params).expect_err(case).to_string();
            assert!(err.contains("device link profile `") && err.contains(expect), "{case}: {err}");
            assert_eq!(state(s), before, "{case}: unchanged");
        }
        let _ = std::fs::remove_dir_all(dir);
    };
    refused(&mut patches(8), &cmyk_identity_link(), "it takes CMYK colours and the document is RGB", "a CMYK link on an RGB document");
    refused(&mut cmyk_patches(), &swap_link(), "it takes RGB colours and the document is CMYK", "an RGB link on a CMYK document");
    refused(&mut patches(8), &rgb_to_cmyk_link(), "it goes from RGB to CMYK", "an RGB to CMYK link on an RGB document");
    refused(&mut cmyk_patches(), &rgb_to_cmyk_link(), "it takes RGB colours and the document is CMYK", "an RGB to CMYK link on a CMYK document");
    let gray_link = icc(b"link", b"GRAY", b"GRAY", "Gray identity", Some(&identity(1)));
    let lab_link = icc(b"link", b"Lab ", b"Lab ", "Lab identity", Some(&identity(3)));
    for (mode, own, name) in [("lab", &lab_link, "Lab"), ("grayscale", &gray_link, "Grayscale")] {
        let new = || {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "background": "#c81e1e"})).unwrap();
            s
        };
        // The row was greyed for these documents with RGB and CMYK links installed.
        refused(&mut new(), &swap_link(), &format!("it takes RGB colours and the document is {name}"), &format!("an RGB link on a {name} document"));
        refused(&mut new(), &cmyk_identity_link(), &format!("it takes CMYK colours and the document is {name}"), &format!("a CMYK link on a {name} document"));
        // A link of the document's own mode was not measured there.
        refused(&mut new(), own, "RGB and CMYK documents only", &format!("a {name} link on a {name} document"));
        refused(&mut patches(8), own, &format!("it takes {name} colours and the document is RGB"), &format!("a {name} link on an RGB document"));
    }
}

#[test]
fn one_history_state_undo_and_flatten() {
    let (dir, path) = profile_file("history", &swap_link());
    let mut s = patches(8);
    let before = state(&s);
    s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
    let history = s.active().unwrap().history.entries();
    assert_eq!(history.len(), before.0 + 1, "one state");
    assert_eq!(history.last().map(String::as_str), Some("Convert to Profile"));
    assert_eq!(levels(&s, "Patch 2", 15), [200, 60, 30]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(levels(&s, "Patch 2", 15), [30, 60, 200]);
    assert_eq!(fill_levels(&s), [255, 128, 0]);
    assert_eq!(photocraft_compose::flatten(doc(&s)).px.to_vec(), before.6);

    // Flatten on: the document is flattened first, then the one layer goes through the link.
    let mut s = patches(8);
    let tag = doc(&s).icc_profile.clone();
    let r = s.execute("edit.convertToProfile", json!({"profile": path, "flatten": true})).unwrap();
    assert_eq!(r["effect"], "deviceLink");
    let d = doc(&s);
    assert_eq!((d.layers.len(), d.background().is_some(), d.mode, &d.icc_profile), (1, true, ColorMode::Rgb, &tag));
    let name = d.layers[0].name.clone();
    for (x, measured) in [(5, [30, 30, 200]), (15, [200, 60, 30]), (25, [128, 128, 128])] {
        assert!(near(&levels(&s, &name, x), &measured), "x {x}: {:?}", levels(&s, &name, x));
    }
    let history = s.active().unwrap().history.entries();
    assert_eq!((history.len(), history.last().map(String::as_str)), (before.0 + 1, Some("Convert to Profile")));
    let _ = std::fs::remove_dir_all(dir);
}

/// Use Dither stays available: the dithered conversion runs through the same link, and the
/// document keeps mode and profile. (Its values were not measured with Use Dither on.)
#[test]
fn dither_on_still_runs_through_the_link() {
    let (dir, path) = profile_file("dither", &swap_link());
    let mut s = patches(8);
    let (tag, before, entries) = (doc(&s).icc_profile.clone(), layers(&s), s.active().unwrap().history.entries().len());
    let r = s.execute("edit.convertToProfile", json!({"profile": path, "dither": true})).unwrap();
    assert_eq!((r["mode"].as_str(), r["effect"].as_str()), (Some("Rgb"), Some("deviceLink")), "{r}");
    assert_eq!((doc(&s).mode, &doc(&s).icc_profile), (ColorMode::Rgb, &tag));
    assert_eq!(layers(&s), before);
    assert_eq!(s.active().unwrap().history.entries().len(), entries + 1);
    for (i, measured) in [[30, 30, 200], [200, 60, 30], [128, 128, 128]].into_iter().enumerate() {
        for x in 0..10 {
            let got = levels(&s, &format!("Patch {}", i + 1), i as i32 * 10 + x);
            assert!(near(&got, &measured), "patch {}: {got:?}, link gives {measured:?}", i + 1);
        }
    }
    assert!(near(&levels(&s, "Hidden", 5), &[0, 128, 255]) && near(&fill_levels(&s), &[0, 128, 255]));
    let _ = std::fs::remove_dir_all(dir);
}

/// The Device Link row of #14259 lists the installed links that fit the document, by
/// description, and nothing else.
#[test]
fn installed_links_that_fit_a_document_are_listed() {
    with_user_dir("links-27657", |dir| {
        std::fs::write(dir.join("b-swap.icc"), swap_link()).unwrap();
        std::fs::write(dir.join("a-cmyk.icc"), cmyk_identity_link()).unwrap();
        std::fs::write(dir.join("c-rgb-to-cmyk.icc"), rgb_to_cmyk_link()).unwrap();
        std::fs::write(dir.join("d-another.icc"), icc(b"link", b"RGB ", b"RGB ", "Another RGB link", Some(&identity(3)))).unwrap();
        std::fs::write(dir.join("srgb.icc"), Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
        std::fs::write(dir.join("abstract.icc"), icc(b"abst", b"Lab ", b"Lab ", "An abstract profile", Some(&identity(3)))).unwrap();
        // The listing is cached: have it read the folder again now that the files are there.
        installed_profiles::set_user_dir(Some(dir.to_path_buf()));
        let found = installed_profiles::scan(&[dir.to_path_buf()]);
        assert_eq!(found.len(), 6);
        let names = |mode| installed_profiles::links_for(&found, mode).into_iter().map(|p| p.description).collect::<Vec<_>>();
        assert_eq!(names(ColorMode::Rgb), ["Another RGB link", SWAP], "by description; not the link that ends in CMYK");
        assert_eq!(names(ColorMode::Cmyk), [CMYK_IDENTITY]);
        for mode in [ColorMode::Lab, ColorMode::Grayscale, ColorMode::Indexed, ColorMode::Duotone, ColorMode::Multichannel, ColorMode::Bitmap] {
            assert!(names(mode).is_empty(), "{mode:?}");
        }
        assert!(found.iter().filter(|p| p.is_device_link()).all(|p| !p.is_destination()), "kept out of the profile lists");
        let own = |p: &InstalledProfile| std::path::Path::new(&p.path).starts_with(dir);
        let installed: Vec<String> = installed_profiles::device_links_for(ColorMode::Rgb).into_iter().filter(own).map(|p| p.description).collect();
        assert_eq!(installed, ["Another RGB link", SWAP]);

        // The command says where each link ends, and can list by it.
        let mut s = crate::session();
        let ours = |r: &Value| -> Vec<(String, String, String)> {
            let field = |p: &Value, key: &str| p[key].as_str().unwrap_or("-").to_string();
            let listed = r["profiles"].as_array().unwrap().iter();
            listed
                .filter(|p| std::path::Path::new(p["path"].as_str().unwrap()).starts_with(dir))
                .map(|p| (field(p, "description"), field(p, "colorSpace"), field(p, "output")))
                .collect()
        };
        let all = ours(&s.execute("edit.installedProfiles", json!({"class": "deviceLink"})).unwrap());
        let row = |name: &str, from: &str, to: &str| (name.to_string(), from.to_string(), to.to_string());
        assert_eq!(
            all,
            [row("Another RGB link", "rgb", "rgb"), row(CMYK_IDENTITY, "cmyk", "cmyk"), row("RGB to CMYK", "rgb", "cmyk"), row(SWAP, "rgb", "rgb")]
        );
        let rgb = ours(&s.execute("edit.installedProfiles", json!({"class": "deviceLink", "colorSpace": "rgb", "output": "rgb"})).unwrap());
        assert_eq!(rgb, [row("Another RGB link", "rgb", "rgb"), row(SWAP, "rgb", "rgb")]);
        let to_cmyk = ours(&s.execute("edit.installedProfiles", json!({"output": "cmyk"})).unwrap());
        assert_eq!(to_cmyk, [row(CMYK_IDENTITY, "cmyk", "cmyk"), row("RGB to CMYK", "rgb", "cmyk")], "only device links have an output");
        // Other profiles have no `output`, and are listed as before without the filter.
        let other = ours(&s.execute("edit.installedProfiles", json!({"class": "abstract"})).unwrap());
        assert_eq!(other, [row("An abstract profile", "lab", "-")]);
        assert_eq!(ours(&s.execute("edit.installedProfiles", json!({"output": "any"})).unwrap()).len(), 6);
        for bad in [json!({"output": "ncolor"}), json!({"output": 3}), json!({"output": []})] {
            assert!(s.execute("edit.installedProfiles", bad).is_err());
        }
    });
}

/// A recorded Convert to Profile step: the document reference, the profile's name in `T   ` and
/// the integer `sdwM` when given.
fn convert_step(profile: &str, shadow_mode: Option<i32>) -> String {
    let target = D::Reference(vec![ReferenceItem::Enumerated {
        class: Class { name: UnicodeString::new_nul(""), class_id: Id::new("Dcmn") },
        type_id: Id::new("Ordn"),
        value: Id::new("Trgt"),
    }]);
    let mut d = Descriptor::new("null").with("null", target).with("T   ", D::Text(UnicodeString::new_nul(profile)));
    if let Some(value) = shadow_mode {
        d = d.with("sdwM", D::Integer(value));
    }
    let file = AtnFile {
        name: UnicodeString::new_nul("Links"),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul("Run the link"),
            items: vec![AtnItem {
                event: AtnEvent::name("convertToProfile"),
                dictionary: b"Convert to Profile".to_vec(),
                descriptor: Some(d),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    b64_encode(&atn::write(&file).unwrap())
}

#[test]
fn an_action_step_naming_an_installed_link_runs_it() {
    with_user_dir("action-27657", |dir| {
        std::fs::write(dir.join("swap.icc"), swap_link()).unwrap();
        installed_profiles::set_user_dir(Some(dir.to_path_buf()));
        // As recorded (6), and as it also replays: with -1, and without the value.
        for shadow_mode in [Some(6), Some(-1), None] {
            let mut s = patches(8);
            let tag = doc(&s).icc_profile.clone();
            let loaded = s.execute("actions.load", json!({"data": convert_step(SWAP, shadow_mode)})).unwrap();
            assert_eq!(loaded["unsupported"], json!([]), "{shadow_mode:?}: {loaded}");
            let played = s.execute("actions.play", json!({"action": loaded["actions"][0]})).unwrap();
            assert!(played["ran"] == 1 && played.get("failed").is_none(), "{shadow_mode:?}: {played}");
            assert_eq!(levels(&s, "Patch 1", 5), [30, 30, 200], "{shadow_mode:?}");
            assert_eq!((doc(&s).mode, &doc(&s).icc_profile), (ColorMode::Rgb, &tag));
        }
        // A link that is not installed is reported as before, and so is a built-in name with a
        // device link's `sdwM`.
        for (name, shadow_mode) in [("A link nobody installed", Some(6)), ("A link nobody installed", None), ("sRGB IEC61966-2.1", Some(6))] {
            let mut s = patches(8);
            let loaded = s.execute("actions.load", json!({"data": convert_step(name, shadow_mode)})).unwrap();
            assert_eq!(loaded["unsupported"].as_array().map(Vec::len), Some(1), "{name}: {loaded}");
        }
        // A built-in name still imports as it did.
        let mut s = patches(8);
        let loaded = s.execute("actions.load", json!({"data": convert_step("Display P3", Some(-1))})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "{loaded}");

        // Recorded here, the step names the link by its description with `sdwM` 6, and replays.
        let path = dir.join("swap.icc").to_string_lossy().into_owned();
        let mut s = patches(8);
        s.execute("actions.record", json!({"name": "Swap"})).unwrap();
        s.execute("edit.convertToProfile", json!({"profile": path})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let saved = s.execute("actions.save", json!({"action": "Swap"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "{saved}");
        let data = saved["data"].as_str().unwrap();
        let file = atn::parse(&b64_decode(data).unwrap()).unwrap();
        let [step] = file.actions[0].items.as_slice() else { panic!("expected one step") };
        let d = step.descriptor.as_ref().unwrap();
        assert!(matches!(d.get("T   "), Some(D::Text(t)) if t.to_string_lossy() == SWAP), "{d:?}");
        assert!(matches!(d.get("sdwM"), Some(D::Integer(6))), "{d:?}");
        let mut replayed = patches(8);
        let loaded = replayed.execute("actions.load", json!({"data": data})).unwrap();
        assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
        replayed.execute("actions.play", json!({"action": loaded["actions"][0]})).unwrap();
        assert_eq!(levels(&replayed, "Patch 2", 15), [200, 60, 30]);

        // The same file under another spelling of its path is the same link.
        let spelled = dir.join(".").join("swap.icc").to_string_lossy().into_owned();
        assert_ne!(spelled, path);
        let mut s = patches(8);
        s.execute("actions.record", json!({"name": "Swap again"})).unwrap();
        s.execute("edit.convertToProfile", json!({"profile": spelled})).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        let saved = s.execute("actions.save", json!({"action": "Swap again"})).unwrap();
        assert_eq!(saved["skipped"], json!([]), "{saved}");
        let file = atn::parse(&b64_decode(saved["data"].as_str().unwrap()).unwrap()).unwrap();
        let d = file.actions[0].items[0].descriptor.as_ref().unwrap();
        assert!(matches!(d.get("T   "), Some(D::Text(t)) if t.to_string_lossy() == SWAP), "{d:?}");
        assert!(matches!(d.get("sdwM"), Some(D::Integer(6))), "{d:?}");

        // A hard link to it, outside the profile folder, is the same file too.
        let other = std::env::temp_dir().join(format!("pc-27657-hardlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&other);
        std::fs::create_dir_all(&other).unwrap();
        let linked = other.join("copy.icc");
        if std::fs::hard_link(dir.join("swap.icc"), &linked).is_ok() {
            let mut s = patches(8);
            s.execute("actions.record", json!({"name": "Swap hard"})).unwrap();
            s.execute("edit.convertToProfile", json!({"profile": linked.to_string_lossy()})).unwrap();
            s.execute("actions.stop", json!({})).unwrap();
            let saved = s.execute("actions.save", json!({"action": "Swap hard"})).unwrap();
            assert_eq!(saved["skipped"], json!([]), "{saved}");
        }
        let _ = std::fs::remove_dir_all(&other);
    });
}

/// Two installed links can share a description, and a link can be named like a built-in profile:
/// a saved step never replays as another profile than the one it was recorded with. (A step that
/// cannot be saved by name is refused by Save Actions, as a step with any other profile file is.)
#[test]
fn a_saved_step_replays_the_link_it_was_recorded_with() {
    with_user_dir("action-names-27657", |dir| {
        // Listed by description, then by path: the identity link comes first.
        std::fs::write(dir.join("a.icc"), icc(b"link", b"RGB ", b"RGB ", "Twins", Some(&identity(3)))).unwrap();
        std::fs::write(dir.join("b.icc"), icc(b"link", b"RGB ", b"RGB ", "Twins", Some(&lut16(3, 3, |at| vec![full(at[2]), full(at[1]), full(at[0])]))))
            .unwrap();
        installed_profiles::set_user_dir(Some(dir.to_path_buf()));
        let record = |file: &str| {
            let mut s = patches(8);
            s.execute("actions.record", json!({"name": "Twin"})).unwrap();
            s.execute("edit.convertToProfile", json!({"profile": dir.join(file).to_string_lossy()})).unwrap();
            s.execute("actions.stop", json!({})).unwrap();
            s.execute("actions.save", json!({"action": "Twin"})).map(|saved| saved["data"].as_str().unwrap().to_string())
        };
        let replay = |data: &str| {
            let mut s = patches(8);
            let loaded = s.execute("actions.load", json!({"data": data})).unwrap();
            assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
            s.execute("actions.play", json!({"action": loaded["actions"][0]})).unwrap();
            levels(&s, "Patch 1", 5)
        };
        // The name would lead to the identity link, so the swap link's step is not saved under it.
        let err = record("b.icc").unwrap_err().to_string();
        assert!(err.contains("has no Photoshop equivalent"), "{err}");
        assert_eq!(replay(&record("a.icc").unwrap()), [200, 30, 30], "the identity link");

        // A link named like a built-in profile: `sdwM` 6 says it is the link.
        std::fs::write(dir.join("p3.icc"), icc(b"link", b"RGB ", b"RGB ", "Display P3", Some(&lut16(3, 3, |at| vec![full(at[2]), full(at[1]), full(at[0])]))))
            .unwrap();
        installed_profiles::set_user_dir(Some(dir.to_path_buf()));
        let run = |shadow_mode: Option<i32>| {
            let mut s = patches(8);
            let tag = doc(&s).icc_profile.clone();
            let loaded = s.execute("actions.load", json!({"data": convert_step("Display P3", shadow_mode)})).unwrap();
            assert_eq!(loaded["unsupported"], json!([]), "{loaded}");
            s.execute("actions.play", json!({"action": loaded["actions"][0]})).unwrap();
            (levels(&s, "Patch 1", 5), doc(&s).icc_profile == tag)
        };
        assert_eq!(run(Some(6)), (vec![30, 30, 200], true), "the link: swapped, and still sRGB");
        let (converted, same_tag) = run(Some(-1));
        assert!(!same_tag && converted != [30, 30, 200], "the built-in profile: converted to Display P3, {converted:?}");
        assert_eq!(replay(&record("p3.icc").unwrap()), [30, 30, 200], "recorded with the link, it replays the link");
    });
}

/// The cases the issue marks as not measured are still refused, with an error that names the
/// case, and the document stays as it was.
#[test]
fn not_measured_cases_keep_the_refusal() {
    let (dir, path) = profile_file("unmeasured", &swap_link());
    let refused = |s: &mut Session, expect: &str, case: &str| {
        let before = state(s);
        for params in [json!({"profile": path}), json!({"profile": path, "flatten": true, "dither": true})] {
            let err = s.execute("edit.convertToProfile", params).expect_err(case).to_string();
            assert!(err.contains(&format!("device link profile `{SWAP}`")) && err.contains(expect), "{case}: {err}");
            assert_eq!(state(s), before, "{case}: unchanged");
        }
    };
    refused(&mut patches(16), "8-bit documents only for now (this one has 16 bits)", "16-bit RGB");
    refused(&mut patches(32), "8-bit documents only for now (this one has 32 bits)", "32-bit RGB");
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
        refused(&mut s, &format!("device links are not applied to {mode:?} documents"), &format!("{mode:?}"));
    }
    // A 16-bit CMYK document with a CMYK link.
    let (cmyk_dir, cmyk_path) = profile_file("unmeasured-cmyk", &cmyk_identity_link());
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 16, "mode": "cmyk", "background": "#c81e1e"})).unwrap();
    let before = state(&s);
    let err = s.execute("edit.convertToProfile", json!({"profile": cmyk_path})).unwrap_err().to_string();
    assert!(err.contains("this one has 16 bits"), "{err}");
    assert_eq!(state(&s), before);
    let _ = std::fs::remove_dir_all(cmyk_dir);
    let _ = std::fs::remove_dir_all(dir);
}

/// A refusal comes before a floating selection is dropped, so it too leaves the document as it is.
#[test]
fn a_refused_link_is_refused_before_a_floating_selection_drops() {
    let admit = |s: &Session, path: &str| crate::color_cmds::admit_profile_command(s, "edit.convertToProfile", &json!({"profile": path}));
    let (dir, path) = profile_file("floating", &swap_link());
    assert!(admit(&patches(8), &path).is_ok());
    let err = admit(&patches(16), &path).unwrap_err().to_string();
    assert!(err.contains("8-bit documents only"), "{err}");
    let err = admit(&cmyk_patches(), &path).unwrap_err().to_string();
    assert!(err.contains("it takes RGB colours"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn junk_links_are_errors_not_panics() {
    let good = swap_link();
    // Cut anywhere, the file is refused or runs; it never panics.
    let mut files: Vec<Vec<u8>> = [0, 4, 24, 127, 128, 132, 140, 180, 300, 340, 400].iter().filter_map(|n| good.get(..*n).map(<[u8]>::to_vec)).collect();
    files.push(good[..good.len() - 1].to_vec());
    // A header that says CMYK over tables with three channels, either way round.
    files.push(icc(b"link", b"CMYK", b"CMYK", "Says CMYK", Some(&identity(3))));
    files.push(icc(b"link", b"RGB ", b"CMYK", "Ends in CMYK", Some(&identity(3))));
    files.push(icc(b"link", b"RGB ", b"RGB ", "Four inks", Some(&identity(4))));
    // Output spaces that are no colour space, and a link without a table.
    files.push(icc(b"link", b"RGB ", b"\0\0\0\0", "No output", Some(&identity(3))));
    files.push(icc(b"link", b"RGB ", b"zzzz", "Odd output", Some(&identity(3))));
    files.push(icc(b"link", b"RGB ", b"RGB ", "No table", None));
    // Grid sizes of none and one, and a table that ends early.
    for grid in [0, 1, 255] {
        let mut table = identity(3);
        table[10] = grid;
        files.push(icc(b"link", b"RGB ", b"RGB ", "Odd grid", Some(&table)));
    }
    let table = identity(3);
    files.push(icc(b"link", b"RGB ", b"RGB ", "Short table", Some(&table[..table.len() - 9])));
    for (i, bytes) in files.iter().enumerate() {
        let (dir, path) = profile_file("junk", bytes);
        for params in [json!({"profile": path}), json!({"profile": path, "dither": true, "intent": "absolute"})] {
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
    // The link without a table says so.
    let (dir, path) = profile_file("no-table", &icc(b"link", b"RGB ", b"RGB ", "No table", None));
    let err = patches(8).execute("edit.convertToProfile", json!({"profile": path})).unwrap_err().to_string();
    assert!(err.contains("it has no AToB table"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

/// `patches(8)` with "Patch 1" turned into a Smart Object.
pub(crate) fn patches_with_smart_object() -> Session {
    let mut s = patches(8);
    let id = layer(&s, "Patch 1").id;
    s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": id.0})).unwrap();
    assert!(matches!(layer(&s, "Patch 1").content, LayerContent::Smart(_)), "Patch 1 is a Smart Object");
    s
}

/// A link would change only a Smart Object's displayed pixels, and its next render would bring
/// the old colours back. So the link is refused while one is kept, before anything changes (also
/// before a floating selection drops). Rasterize Smart Objects or Flatten turn it into pixels
/// first, and then the link runs.
#[test]
fn a_link_is_refused_while_a_smart_object_would_lose_it() {
    let (dir, path) = profile_file("smart", &swap_link());
    let mut s = patches_with_smart_object();
    let before = state(&s);
    for params in [json!({"profile": path}), json!({"profile": path, "dither": true}), json!({"profile": path, "rasterizePlaced": false})] {
        let err = s.execute("edit.convertToProfile", params.clone()).expect_err("refused").to_string();
        assert!(err.contains("device link profile `") && err.contains("Smart Object `Patch 1`") && err.contains("rasterizePlaced"), "{params}: {err}");
        assert_eq!(state(&s), before, "{params}: nothing changes, no history state");
        let err = crate::color_cmds::admit_profile_command(&s, "edit.convertToProfile", &params).expect_err("refused before the drop").to_string();
        assert!(err.contains("Smart Object `Patch 1`"), "{params}: {err}");
    }

    // Rasterized first: the object is pixels, and they go through the link.
    let r = s.execute("edit.convertToProfile", json!({"profile": path, "rasterizePlaced": true})).unwrap();
    assert_eq!(r["effect"].as_str(), Some("deviceLink"), "{r}");
    assert!(matches!(layer(&s, "Patch 1").content, LayerContent::Raster(_)));
    assert_eq!(levels(&s, "Patch 1", 5), [30, 30, 200]);

    // Flattened first: one Background, through the link.
    let mut s = patches_with_smart_object();
    s.execute("edit.convertToProfile", json!({"profile": path, "flatten": true})).unwrap();
    assert_eq!(doc(&s).layers.len(), 1);
    assert_eq!(levels(&s, "Background", 5), [30, 30, 200]);
    let _ = std::fs::remove_dir_all(dir);
}
