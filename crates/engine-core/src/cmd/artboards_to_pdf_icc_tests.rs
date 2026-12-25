//! Artboards to PDF tags its pages with the document's colour profile (#13653): ticked, each page's
//! resources map its DeviceRGB image to the profile through a `DefaultRGB` ICCBased colour space;
//! unticked, or with a profile that can't describe RGB, no page has a ColorSpace resource.

// ICC writer/test foundation adapted from rmsff's released PhotoCraft PR #16029.
use super::{PdfRgbProfile, Session, raster_pdf_masked};
use crate::Result;
use serde_json::{Value, json};
use std::{io::Read as _, sync::Arc};

use craft_cms::Builtin;

/// An RGB document with two artboards, tagged with `profile`.
fn session(profile: Option<Arc<Vec<u8>>>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 200, "depth": 8, "resolution": 72})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 100, 100], "name": "One"})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [200, 0, 100, 50], "name": "Two"})).unwrap();
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = profile;
    s
}

/// Runs Artboards to PDF with `params` and returns the file's bytes.
fn export(s: &mut Session, _tag: &str, params: Value) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boards.pdf");
    let mut params = params;
    params["path"] = json!(path.to_string_lossy());
    s.execute("file.export.artboardsToPdf", params).map(|_| std::fs::read(&path).unwrap())
}

/// Each page object's dictionary, in file order.
fn pages(pdf: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(pdf).into_owned();
    text.split(" 0 obj\n").filter(|o| o.starts_with("<< /Type /Page ")).map(|o| o.lines().next().unwrap_or_default().to_string()).collect()
}

// Follow the final startxref as a byte offset; image and ICC streams are binary.
fn xref_tail(pdf: &[u8]) -> &str {
    let tag = b"startxref\n";
    let at = pdf.windows(tag.len()).rposition(|window| window == tag).unwrap() + tag.len();
    let xref: usize = std::str::from_utf8(&pdf[at..]).unwrap().lines().next().unwrap().parse().unwrap();
    assert!(pdf[xref..].starts_with(b"xref\n"));
    std::str::from_utf8(&pdf[xref..]).unwrap()
}

/// The body of object `n` (from after its `n 0 obj` line), found through the xref table.
fn object(pdf: &[u8], n: usize) -> &[u8] {
    let line = xref_tail(pdf).lines().nth(2 + n).unwrap();
    let at: usize = line[..10].parse().unwrap();
    let head = format!("{n} 0 obj\n");
    assert!(pdf[at..].starts_with(head.as_bytes()), "xref entry {n} points at its object");
    &pdf[at + head.len()..]
}

/// The profile bytes and dictionary of the ICCBased stream each page's DefaultRGB names.
fn default_rgb_profiles(pdf: &[u8]) -> Vec<(String, Vec<u8>)> {
    pages(pdf)
        .iter()
        .map(|page| {
            let rest = page.split("/DefaultRGB [/ICCBased ").nth(1).unwrap_or_else(|| panic!("no DefaultRGB in {page}"));
            let n: usize = rest.split(' ').next().unwrap().parse().unwrap();
            let body = object(pdf, n);
            let start = body.windows(8).position(|w| w == b"\nstream\n").unwrap();
            let dict = String::from_utf8_lossy(&body[..start]).into_owned();
            let len: usize = dict.split("/Length ").nth(1).unwrap().split([' ', '>']).next().unwrap().parse().unwrap();
            let data = body[start + 8..start + 8 + len].to_vec();
            assert!(body[start + 8 + len..].starts_with(b"\nendstream\nendobj\n"));
            (dict, data)
        })
        .collect()
}

#[test]
fn ticked_by_default_every_page_maps_rgb_to_the_documents_profile() {
    let profile = Builtin::DisplayP3.profile().to_bytes();
    let mut s = session(Some(profile.clone()));
    let pdf = export(&mut s, "default", json!({})).unwrap();
    let found = default_rgb_profiles(&pdf);
    assert_eq!(found.len(), 2, "one per page");
    for (dict, data) in &found {
        assert_eq!(data.as_slice(), profile.as_slice(), "the PDF holds the document's profile byte for byte");
        assert!(dict.contains("/N 3"), "{dict}");
    }
    // The page images stay DeviceRGB; DefaultRGB is what tags them.
    assert_eq!(String::from_utf8_lossy(&pdf).matches("/ColorSpace /DeviceRGB").count(), 2);
}

#[test]
fn ticked_explicitly_writes_the_profile_once_for_all_pages() {
    let profile = Builtin::Srgb.profile().to_bytes();
    let mut s = session(Some(profile.clone()));
    let pdf = export(&mut s, "true", json!({"includeIcc": true})).unwrap();
    assert_eq!(String::from_utf8_lossy(&pdf).matches("/ICCBased").count(), 2);
    assert_eq!(String::from_utf8_lossy(&pdf).matches("/N 3").count(), 1, "a single profile object");
    assert!(default_rgb_profiles(&pdf).iter().all(|(_, data)| data.as_slice() == profile.as_slice()));
}

#[test]
fn unticked_no_page_has_a_colour_space_resource() {
    let mut s = session(Some(Builtin::Srgb.profile().to_bytes()));
    let pdf = export(&mut s, "false", json!({"includeIcc": false})).unwrap();
    let pages = pages(&pdf);
    assert_eq!(pages.len(), 2);
    assert!(pages.iter().all(|p| !p.contains("/ColorSpace")), "{pages:?}");
    assert!(!String::from_utf8_lossy(&pdf).contains("ICCBased"));
}

/// 128 zero bytes with only the RGB colour space in the header: not a profile the ICC parser reads.
fn rgb_header_only() -> Arc<Vec<u8>> {
    let mut bytes = vec![0u8; 128];
    bytes[16..20].copy_from_slice(b"RGB ");
    Arc::new(bytes)
}

/// sRGB relabelled as an RGB device link: readable and RGB, but not a colour space.
fn rgb_device_link() -> Arc<Vec<u8>> {
    let mut bytes = Builtin::Srgb.profile().to_bytes().to_vec();
    bytes[12..16].copy_from_slice(b"link");
    let link = craft_cms::Profile::parse(&bytes).expect("a readable device link");
    assert!(link.class == craft_cms::ProfileClass::DeviceLink && link.color_space == craft_cms::ColorSpace::Rgb);
    Arc::new(bytes)
}

#[test]
fn a_profile_that_is_not_rgb_or_unreadable_is_left_out() {
    let gray = Builtin::SGray.profile().to_bytes();
    let cmyk = Builtin::CoatedCmyk.profile().to_bytes();
    for (tag, profile) in [
        ("gray", Some(gray)),
        ("cmyk", Some(cmyk)),
        ("short", Some(Arc::new(b"RGB junk".to_vec()))),
        ("rgb header only", Some(rgb_header_only())),
        ("rgb device link", Some(rgb_device_link())),
        ("rgb without colorimetry", Some(rgb_without_colorimetry())),
        ("rgb abstract", Some(rgb_class(b"abst"))),
        ("rgb named color", Some(rgb_class(b"nmcl"))),
        ("rgb unknown class", Some(rgb_class(b"nope"))),
        ("rgb tag out of range", Some(rgb_tag_out_of_range())),
        ("rgb unknown major version", Some(rgb_major_version(6))),
        ("rgb major version 5", Some(rgb_major_version(5))),
        ("none", None),
    ] {
        let mut s = session(profile);
        let pdf = export(&mut s, tag, json!({"includeIcc": true})).unwrap_or_else(|e| panic!("{tag}: {e}"));
        let pages = pages(&pdf);
        assert_eq!(pages.len(), 2, "{tag}");
        assert!(pages.iter().all(|p| !p.contains("/ColorSpace")), "{tag}: {pages:?}");
    }
}

#[test]
fn a_wrong_typed_include_icc_is_an_error() {
    let mut s = session(Some(Builtin::Srgb.profile().to_bytes()));
    for v in [json!("yes"), json!(1), json!([true]), json!({})] {
        let e = export(&mut s, "bad", json!({"includeIcc": v})).expect_err(&format!("includeIcc {v}"));
        assert!(e.to_string().contains("includeIcc"), "{e}");
    }
}

/// As for the command's other params, `null` means "not set".
#[test]
fn a_null_include_icc_takes_the_default() {
    let mut s = session(Some(Builtin::Srgb.profile().to_bytes()));
    let pdf = export(&mut s, "null", json!({"includeIcc": null})).unwrap();
    assert_eq!(default_rgb_profiles(&pdf).len(), 2);
}

/// `iccOmitted` tells a profile that could not be written from a document that has none.
#[test]
fn the_reply_reports_an_omitted_profile_only_when_there_was_one_to_write() {
    let cmyk = Builtin::CoatedCmyk.profile().to_bytes();
    let srgb = Builtin::Srgb.profile().to_bytes();
    for (profile, include, omitted) in [(None, true, false), (Some(cmyk.clone()), true, true), (Some(cmyk), false, false), (Some(srgb), true, false)] {
        for mode in ["multiPage", "perArtboard"] {
            let mut s = session(profile.clone());
            let dir = tempfile::tempdir().unwrap();
            let params = json!({"dir": dir.path().to_string_lossy(), "prefix": "p", "mode": mode, "includeIcc": include});
            let reply = s.execute("file.export.artboardsToPdf", params).unwrap();
            assert_eq!(reply["iccOmitted"], omitted, "{mode}, includeIcc {include}: {reply}");
        }
    }
}

/// The profile comes after every page's objects, a soft mask included (Include Background in
/// Export unticked), and every page points at it.
#[test]
fn xref_offsets_point_at_every_object_with_the_profile() {
    let jpeg = vec![0xff, 0xd8, 0xff, 0xd9];
    let bytes = Builtin::Srgb.profile().to_bytes();
    let version = craft_cms::Profile::parse(&bytes).unwrap().version;
    let icc = PdfRgbProfile { bytes: &bytes, version };
    let pdf = raster_pdf_masked(&[(2, 3, 72.0, jpeg.clone(), None), (4, 5, 72.0, jpeg, Some(vec![0x78, 0x9c]))], Some(icc));
    let text = String::from_utf8_lossy(&pdf).into_owned();
    assert!(text.contains("/Size 11 "), "catalog, page tree, 3 objects for the first page, 4 with its mask for the second, and the profile");
    for n in 1..=10 {
        object(&pdf, n);
    }
    assert!(object(&pdf, 10).starts_with(b"<< /N 3 "));
    assert_eq!(text.matches("/DefaultRGB [/ICCBased 10 0 R]").count(), 2);
}

/// A readable RGB header without a matrix/TRC or AToB mapping cannot describe page colours.
fn rgb_without_colorimetry() -> Arc<Vec<u8>> {
    let mut bytes = Builtin::Srgb.profile().to_bytes().to_vec();
    bytes.truncate(132);
    bytes[..4].copy_from_slice(&132_u32.to_be_bytes());
    bytes[128..132].copy_from_slice(&0_u32.to_be_bytes());
    let parsed = craft_cms::Profile::parse(&bytes).unwrap();
    assert!(parsed.device_to_pcs(craft_cms::Intent::RelativeColorimetric).is_err());
    Arc::new(bytes)
}

/// sRGB whose copyright tag became a gamut tag past the profile's end. The CMS drops that tag and reads the rest.
fn rgb_tag_out_of_range() -> Arc<Vec<u8>> {
    let mut bytes = Builtin::Srgb.profile().to_bytes().to_vec();
    let count = u32::from_be_bytes(bytes[128..132].try_into().unwrap()) as usize;
    let entry = (0..count).map(|i| 132 + i * 12).find(|&at| bytes[at..at + 4] == *b"cprt").unwrap();
    let past_the_end = u32::try_from(bytes.len()).unwrap() + 4;
    bytes[entry..entry + 4].copy_from_slice(b"gamt");
    bytes[entry + 4..entry + 8].copy_from_slice(&past_the_end.to_be_bytes());
    craft_cms::Profile::parse(&bytes).expect("the CMS still reads it");
    Arc::new(bytes)
}

fn rgb_major_version(major: u8) -> Arc<Vec<u8>> {
    let mut bytes = Builtin::Srgb.profile().to_bytes().to_vec();
    bytes[8] = major;
    craft_cms::Profile::parse(&bytes).expect("the CMS does not check the version");
    Arc::new(bytes)
}

fn rgb_class(class: &[u8; 4]) -> Arc<Vec<u8>> {
    let mut bytes = Builtin::Srgb.profile().to_bytes().to_vec();
    bytes[12..16].copy_from_slice(class);
    craft_cms::Profile::parse(&bytes).unwrap();
    Arc::new(bytes)
}

#[test]
fn zip_and_document_per_artboard_share_the_exact_source_profile_and_off_switch() {
    let profile = Builtin::DisplayP3.profile().to_bytes();
    for include in [true, false] {
        let mut s = session(Some(profile.clone()));
        let dir = tempfile::tempdir().unwrap();
        let result = s
            .execute(
                "file.export.artboardsToPdf",
                json!({
                    "dir": dir.path().to_string_lossy(), "prefix": "tag-", "mode": "perArtboard", "encoding": "zip", "includeIcc": include
                }),
            )
            .unwrap();
        assert_eq!(result["iccEmbedded"], include);
        let files = result["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        for file in files {
            let pdf = std::fs::read(file.as_str().unwrap()).unwrap();
            let text = String::from_utf8_lossy(&pdf);
            assert_eq!(pages(&pdf).len(), 1);
            assert!(text.contains("/ColorSpace /DeviceRGB") && text.contains("/Filter /FlateDecode"));
            if include {
                let found = default_rgb_profiles(&pdf);
                assert_eq!(found.len(), 1);
                assert_eq!(found[0].1.as_slice(), profile.as_slice());
                assert!(found[0].0.contains("/N 3"));
            } else {
                assert!(pages(&pdf).iter().all(|page| !page.contains("/ColorSpace")));
            }
        }
    }
}

#[test]
fn valid_rgb_profile_on_a_non_rgb_document_does_not_tag_converted_page_samples() {
    let profile = Builtin::DisplayP3.profile().to_bytes();
    assert_eq!(craft_cms::Profile::parse(&profile).unwrap().color_space, craft_cms::ColorSpace::Rgb);
    for command in ["image.mode.cmyk", "image.mode.lab", "image.mode.grayscale"] {
        for encoding in ["jpeg", "zip"] {
            let mut s = session(Some(profile.clone()));
            s.execute(command, json!({})).unwrap();
            assert_ne!(s.active().unwrap().doc.mode, photocraft_color::ColorMode::Rgb);
            // A hostile or inconsistent imported document can carry a valid profile for the wrong model.
            Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = Some(profile.clone());
            let pdf = export(&mut s, "wrong-model", json!({"includeIcc": true, "encoding": encoding})).unwrap();
            let page_dicts = pages(&pdf);
            assert_eq!(page_dicts.len(), 2, "{command}/{encoding}");
            assert!(page_dicts.iter().all(|page| !page.contains("/ColorSpace")), "{command}/{encoding}: {page_dicts:?}");
            assert_eq!(String::from_utf8_lossy(&pdf).matches("/ColorSpace /DeviceRGB").count(), 2);
            assert!(!String::from_utf8_lossy(&pdf).contains("/ICCBased"));
            assert_eq!(s.active().unwrap().doc.icc_profile.as_ref(), Some(&profile), "export does not change the source tag");
        }
    }
}

#[test]
fn pdf_header_and_reply_follow_the_actually_embedded_icc_version() {
    // Both profiles are generated by the pinned, project-owned CMS. The v2 sample is
    // independently written in v2.1 format, not a v4 profile with a changed header.
    let v2 = Arc::new(craft_cms::builtin::srgb_v2());
    assert_eq!(craft_cms::Profile::parse(&v2).unwrap().version, (2, 0x10));
    let v4 = Builtin::DisplayP3.profile().to_bytes();
    assert_eq!(craft_cms::Profile::parse(&v4).unwrap().version, (4, 0x30));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.pdf");
    for (tag, profile, include, header) in [
        ("legacy", Some(v2), true, b"%PDF-1.4\n"),
        ("current", Some(v4.clone()), true, b"%PDF-2.0\n"),
        ("unchecked", Some(v4.clone()), false, b"%PDF-1.4\n"),
        ("missing", None, true, b"%PDF-1.4\n"),
        ("converted", Some(v4), true, b"%PDF-1.4\n"),
    ] {
        let mut s = session(profile.clone());
        if tag == "converted" {
            s.execute("image.mode.cmyk", json!({})).unwrap();
            Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = profile.clone();
        }
        let result = s.execute("file.export.artboardsToPdf", json!({"path": path, "includeIcc": include, "encoding": "zip"})).unwrap();
        let pdf = std::fs::read(&path).unwrap();
        assert!(pdf.starts_with(header), "{tag}");
        let expected = profile.filter(|_| include && tag != "converted");
        assert_eq!(result["iccEmbedded"], expected.is_some(), "{tag}");
        if let Some(expected) = expected {
            let found = default_rgb_profiles(&pdf);
            assert_eq!(found.len(), 2, "{tag}");
            let declared = u32::from_be_bytes(expected[..4].try_into().unwrap()) as usize;
            assert_eq!(declared, expected.len(), "the generated fixture is a complete ICC profile");
            assert!(found.iter().all(|(_, bytes)| bytes.len() == declared && bytes == expected.as_ref()), "{tag}");
        } else {
            assert!(pages(&pdf).iter().all(|page| !page.contains("/ColorSpace")), "{tag}");
        }
    }
}

#[test]
fn float_rgb_keeps_zip_samples_but_embeds_only_a_linear_profile() {
    assert_float_rgb_midpoint(true);
}

#[test]
fn float_rgb_default_jpeg_keeps_the_linear_midpoint_and_only_its_matching_profile() {
    assert_float_rgb_midpoint(false);
}

fn assert_float_rgb_midpoint(zip: bool) {
    use photocraft_geom::Rect;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("float-board.pdf");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": 32, "resolution": 72})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Synthetic midpoint"})).unwrap();
    let state = s.active_mut().unwrap();
    let id = state.active_layer.unwrap();
    let doc = Arc::make_mut(state.doc_mut());
    let pixels = [0.25, 0.5, 0.75, 1.0].repeat(64);
    doc.layer_mut(id).unwrap().surface_mut().unwrap().write_region(Rect::new(0, 0, 8, 8), &pixels);
    s.execute("layer.new.artboardFromLayers", json!({"name":"Float Board"})).unwrap();

    let mut preceding_samples = None;
    for (builtin, expected_embedded, header) in [(Builtin::Srgb, false, b"%PDF-1.4\n"), (Builtin::LinearSrgb, true, b"%PDF-2.0\n")] {
        let profile = builtin.profile().to_bytes();
        Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = Some(profile.clone());
        let mut params = json!({"path":path,"includeIcc":true});
        if zip {
            params["encoding"] = json!("zip");
        }
        let result = s.execute("file.export.artboardsToPdf", params).unwrap();
        let pdf = std::fs::read(&path).unwrap();
        assert_eq!(result["iccEmbedded"], expected_embedded);
        assert!(pdf.starts_with(header));
        if expected_embedded {
            let found = default_rgb_profiles(&pdf);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].1.as_slice(), profile.as_slice());
        } else {
            assert!(pages(&pdf).iter().all(|page| !page.contains("/ICCBased")));
        }
        let image = object(&pdf, 5);
        let start = image.windows(8).position(|w| w == b"\nstream\n").unwrap();
        let dict = String::from_utf8_lossy(&image[..start]);
        let filter = if zip { "/FlateDecode" } else { "/DCTDecode" };
        assert!(dict.contains(filter), "{dict}");
        let length: usize = dict.split("/Length ").nth(1).unwrap().split_ascii_whitespace().next().unwrap().parse().unwrap();
        let mut samples = Vec::new();
        let data = &image[start + 8..start + 8 + length];
        assert!(image[start + 8 + length..].starts_with(b"\nendstream\nendobj\n"));
        if !zip {
            let decoded = photocraft_io::import("page.jpg", data).unwrap().document;
            assert_eq!(decoded.bounds(), Rect::new(0, 0, 8, 8));
            let midpoint = decoded.layers[0].surface().unwrap().to_interleaved(Rect::new(4, 4, 5, 5));
            for (&observed, expected) in midpoint[..3].iter().zip([64_u8, 128, 191]) {
                assert!(observed.abs_diff(expected) <= 6, "decoded midpoint {midpoint:?}");
            }
            continue;
        }
        flate2::read::ZlibDecoder::new(data).read_to_end(&mut samples).unwrap();
        assert_eq!(&samples[(4 * 8 + 4) * 3..(4 * 8 + 5) * 3], &[64, 128, 191], "linear samples are quantized, not re-encoded");
        if let Some(previous) = preceding_samples.replace(samples) {
            assert_eq!(preceding_samples.as_ref(), Some(&previous), "tag selection changes no ZIP samples");
        }
    }
}

#[test]
fn pdf_2_trailer_has_matching_content_bound_ids_and_legacy_trailer_is_unchanged() {
    fn id(pdf: &[u8]) -> &str {
        let trailer = xref_tail(pdf).split_once("\ntrailer\n").unwrap().1.lines().next().unwrap();
        let array = trailer.split_once("/ID [").expect("PDF 2.0 has a trailer file ID").1.split_once(']').unwrap().0;
        let ids: Vec<_> = array.split_ascii_whitespace().collect();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1], "first-write IDs match");
        let hex = ids[0].strip_prefix('<').unwrap().strip_suffix('>').unwrap();
        assert_eq!(hex.len(), 32);
        assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()));
        hex
    }

    let profile = Builtin::DisplayP3.profile().to_bytes();
    let mut s = session(Some(profile));
    let first = export(&mut s, "first", json!({})).unwrap();
    assert!(first.starts_with(b"%PDF-2.0\n"));
    for n in 1..=9 {
        object(&first, n);
    }
    let repeated = export(&mut s, "repeat", json!({})).unwrap();
    assert_eq!(id(&first), id(&repeated));
    s.execute("layer.new.artboard", json!({"rect": [0, 100, 40, 50], "name": "Three"})).unwrap();
    let changed = export(&mut s, "changed", json!({})).unwrap();
    assert_ne!(id(&first), id(&changed));

    let legacy = export(&mut s, "legacy", json!({"includeIcc":false})).unwrap();
    assert!(legacy.starts_with(b"%PDF-1.4\n"));
    assert!(!xref_tail(&legacy).split_once("\ntrailer\n").unwrap().1.contains("/ID"));
}
