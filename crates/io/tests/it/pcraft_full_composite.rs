//! With [`ExportOptions::pcraft_full_composite`] on, a `.pcraft` save writes the flattened
//! document at its canvas size as `composite/full.png`, next to the 256 px thumbnail and the
//! 1024 px preview, so other apps can read the whole image without decoding tiles. Off (the
//! default), the save writes only the two reduced previews.

use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_format::zip::ZipReader;
use photocraft_geom::{Rect, Size};
use photocraft_io::{ExportOptions, export};
use photocraft_raster::Surface;

/// A background, a soft Multiply layer at 60 % and a layer that leaves part of the canvas clear.
fn doc(w: u32, h: u32, depth: SampleType) -> Document {
    let mut d = Document::new("full", Size::new(w, h), ColorMode::Rgb, depth);
    let fmt = d.pixel_format();
    let layer = |name: &str, seed: usize, r: Rect| {
        let n = r.width() as usize * r.height() as usize * fmt.bytes_per_pixel();
        let px: Vec<u8> = (0..n).map(|i| ((i * 31 + seed * 17 + i / 7) % 251) as u8).collect();
        Layer::new(name, LayerContent::Raster(Surface::from_interleaved(fmt, r, &px)))
    };
    d.layers.push(layer("Back", 1, Rect::new(0, 0, w as i32, h as i32 / 2)));
    let mut soft = layer("Soft", 2, Rect::new(w as i32 / 4, h as i32 / 4, w as i32, h as i32));
    soft.opacity = 0.6;
    soft.blend = BlendMode::Multiply;
    d.layers.push(soft);
    d
}

fn on() -> ExportOptions {
    ExportOptions { pcraft_full_composite: true, ..Default::default() }
}

/// The bundle's member named by the manifest's `full_composite`, decoded: size and RGBA8 pixels.
fn full_composite(bytes: &[u8]) -> ((u32, u32), Vec<u8>) {
    let png = photocraft_format::read_full_composite(bytes).expect("manifest").expect("the manifest names the full-size composite");
    assert_eq!(png, ZipReader::new(bytes).expect("zip").read_by_name("composite/full.png", usize::MAX).expect("entry"));
    let image = photocraft_codecs::decode(&png).expect("png");
    (image.dimensions(), image.to_rgba8())
}

fn flattened(doc: &Document) -> Vec<u8> {
    photocraft_compose::render(doc, doc.bounds()).to_rgba8().pixels
}

#[test]
/// Cached and uncached native previews retain native RGB samples with their exact profile,
/// independently of the full-preview option, and normalize correctly through the tested CMS policy.
fn reduced_native_previews_carry_their_rgb_profile_without_converting_pixels() {
    use craft_cms::{Builtin, Intent, Profile, Transform};
    use std::sync::Arc;

    for (builtin, normalized) in [(Builtin::Srgb, [64u8, 128, 191]), (Builtin::LinearSrgb, [137, 188, 225]), (Builtin::DisplayP3, [32, 129, 197])] {
        let mut d = Document::new("native", Size::new(1, 1), ColorMode::Rgb, SampleType::F32);
        let profile = builtin.profile().to_bytes();
        d.icc_profile = Some(profile.clone());
        let mut surface = Surface::new(d.pixel_format());
        surface.write_pixel(0, 0, &[0.25, 0.5, 0.75, 1.0]);
        d.layers.push(Layer::new("pixel", LayerContent::Raster(surface)));
        for cached in [false, true] {
            let cache = cached.then(photocraft_io::PcraftExportCache::default);
            for full in [false, true, false] {
                let opts = ExportOptions { pcraft_full_composite: full, pcraft_cache: cache.clone(), ..Default::default() };
                let bytes = export(&d, "native.pcraft", &opts).unwrap().bytes;
                let zip = ZipReader::new(&bytes).unwrap();
                assert_eq!(zip.find("composite/full.png").is_some(), full);
                for name in ["thumb.png", "composite/preview.png"].into_iter().chain(full.then_some("composite/full.png")) {
                    let png = zip.read_by_name(name, usize::MAX).unwrap();
                    let image = photocraft_codecs::decode(&png).unwrap();
                    assert_eq!(image.icc.as_deref(), Some(profile.as_slice()), "{builtin:?}, {cached}, {full}, {name}");
                    assert_eq!(image.to_rgba8(), [64, 128, 191, 255]);
                    assert!(!png_has_srgb(&png));
                    let source = Profile::parse(image.icc.as_ref().unwrap()).unwrap();
                    let transform = Transform::new(&source, Builtin::Srgb.profile(), Intent::RelativeColorimetric, true).unwrap();
                    let mut pixel = [64.0 / 255.0, 128.0 / 255.0, 191.0 / 255.0, 1.0];
                    transform.apply(&mut pixel, 4).expect("convert to sRGB");
                    for (value, expected) in pixel[..3].iter().zip(normalized) {
                        assert!((value * 255.0 - f32::from(expected)).abs() <= 1.0, "{builtin:?}: {pixel:?}");
                    }
                }
            }
        }
        assert!(Arc::ptr_eq(d.icc_profile.as_ref().unwrap(), &profile));
    }
}

/// Saved without its profile (`embed_icc` off), the file holds no profile, so its previews are tagged as an untagged
/// document's are; their pixels are converted to that tag, so a viewer shows the document's colours.
#[test]
fn previews_of_a_save_without_the_profile_are_converted_to_their_tag() {
    use craft_cms::Builtin;

    let off = |cache: Option<photocraft_io::PcraftExportCache>| {
        let mut opts = ExportOptions { pcraft_full_composite: true, pcraft_cache: cache, ..Default::default() };
        opts.encode.embed_icc = false;
        opts
    };
    let previews = |bytes: &[u8]| {
        let zip = ZipReader::new(bytes).unwrap();
        ["thumb.png", "composite/preview.png", "composite/full.png"]
            .map(|name| photocraft_codecs::decode(&zip.read_by_name(name, usize::MAX).unwrap()).unwrap())
    };
    let near = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2);
    // The same pixel as `reduced_native_previews_carry_their_rgb_profile_without_converting_pixels`, with its sRGB values.
    for (builtin, in_srgb) in [(Builtin::Srgb, [64u8, 128, 191]), (Builtin::LinearSrgb, [137, 188, 225]), (Builtin::DisplayP3, [32, 129, 197])] {
        let mut d = Document::new("native", Size::new(1, 1), ColorMode::Rgb, SampleType::F32);
        d.icc_profile = Some(builtin.profile().to_bytes());
        let mut surface = Surface::new(d.pixel_format());
        surface.write_pixel(0, 0, &[0.25, 0.5, 0.75, 1.0]);
        d.layers.push(Layer::new("pixel", LayerContent::Raster(surface)));
        for cache in [None, Some(photocraft_io::PcraftExportCache::default())] {
            let result = export(&d, "native.pcraft", &off(cache)).unwrap();
            assert!(result.warnings.is_empty(), "{builtin:?}: {:?}", result.warnings);
            assert!(photocraft_format::load_from_bytes(&result.bytes).unwrap().icc_profile.is_none(), "{builtin:?}: the file holds no profile");
            for image in previews(&result.bytes) {
                let tag = craft_cms::Profile::parse(image.icc.as_ref().expect("a tag")).unwrap();
                assert!(tag.same_colors(Builtin::Srgb.profile()), "{builtin:?}: tagged as an untagged document's previews");
                let pixel = image.to_rgba8();
                assert!(near(&pixel[..3], &in_srgb), "{builtin:?}: {pixel:?} is not the document's colour in sRGB, {in_srgb:?}");
                assert_eq!(pixel[3], 255, "{builtin:?}: alpha is kept");
            }
        }
    }
    // A gray document: a linear mid gray is lighter than the same value under the gray tag an untagged document gets.
    let mut g = Document::new("gray", Size::new(1, 1), ColorMode::Grayscale, SampleType::F32);
    let mut linear = Builtin::GrayGamma22.profile().clone();
    linear.gray_trc = Some(craft_cms::Curve::Identity);
    g.icc_profile = Some(std::sync::Arc::new(linear.with_encoded_bytes().to_bytes().to_vec()));
    let mut surface = Surface::new(g.pixel_format());
    surface.write_pixel(0, 0, &[0.25, 1.0]);
    g.layers.push(Layer::new("pixel", LayerContent::Raster(surface)));
    let kept = previews(&export(&g, "gray.pcraft", &on()).unwrap().bytes);
    let result = export(&g, "gray.pcraft", &off(None)).unwrap();
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    for (image, kept) in previews(&result.bytes).iter().zip(&kept) {
        let (pixel, kept) = (image.to_rgba8(), kept.to_rgba8());
        assert!(pixel[0] > kept[0] && pixel[0] == pixel[1] && pixel[1] == pixel[2], "{pixel:?} against the linear {kept:?}");
    }
}

/// The compositor reads a CMYK document's inks through its profile, so the previews of a save without the profile are
/// rendered with it: they show the colours the open document has, not those of the same inks in the default CMYK.
#[test]
fn previews_of_a_cmyk_save_without_the_profile_keep_the_documents_colours() {
    let previews = |d: &Document, embed_icc: bool| {
        let mut opts = on();
        opts.encode.embed_icc = embed_icc;
        let result = export(d, "inks.pcraft", &opts).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let zip = ZipReader::new(&result.bytes).unwrap();
        let images = ["thumb.png", "composite/preview.png", "composite/full.png"]
            .map(|name| photocraft_codecs::decode(&zip.read_by_name(name, usize::MAX).unwrap()).unwrap().to_rgba8());
        (photocraft_format::load_from_bytes(&result.bytes).unwrap().icc_profile, images)
    };
    let uncoated = craft_cms::synth::cmyk_profile(&craft_cms::synth::CmykParams {
        description: "Preview synthetic uncoated".into(),
        tvi: [0.26, 0.26, 0.26, 0.3],
        grid_a2b: 5,
        grid_b2a: 9,
        ..Default::default()
    })
    .unwrap();
    let mut d = Document::new("inks", Size::new(1, 1), ColorMode::Cmyk, SampleType::F32);
    let mut surface = Surface::new(d.pixel_format());
    surface.write_pixel(0, 0, &[0.4, 0.6, 0.3, 0.8, 1.0]);
    d.layers.push(Layer::new("pixel", LayerContent::Raster(surface)));
    let (_, untagged) = previews(&d, true);
    d.icc_profile = Some(uncoated.to_bytes());
    let (kept_profile, kept) = previews(&d, true);
    let (profile, without) = previews(&d, false);
    assert!(kept_profile.is_some() && profile.is_none(), "only the save without the profile leaves it out");
    assert_ne!(kept, untagged, "the profile changes the colours of these inks");
    assert_eq!(without, kept, "the previews show the document's colours with or without the profile in the file");
}

/// Inspect chunk boundaries in an encoder-produced PNG for a competing sRGB declaration.
fn png_has_srgb(png: &[u8]) -> bool {
    let mut chunks = &png[8..];
    while chunks.len() >= 12 {
        let len = u32::from_be_bytes(chunks[..4].try_into().unwrap()) as usize;
        if &chunks[4..8] == b"sRGB" {
            return true;
        }
        chunks = &chunks[len + 12..];
    }
    false
}

/// Asserts that `icc` is an RGB profile with an invertible colorant matrix whose `(v, v, v)`
/// has the color of gray `v` in `gray`.
fn assert_rgb_view_of_gray(icc: &[u8], gray: &craft_cms::Profile, what: &str) {
    use craft_cms::{Builtin, ColorSpace, Intent, Profile, Transform, math};
    let rgb = Profile::parse(icc).expect("profile");
    assert_eq!(rgb.color_space, ColorSpace::Rgb, "{what}");
    assert!(math::invert(&rgb.matrix.expect("a colorant matrix")).is_some(), "{what}: the colorant matrix is not invertible");
    let lab = Builtin::LabD50.profile();
    let from_rgb = Transform::new(&rgb, lab, Intent::RelativeColorimetric, false).expect("RGB to Lab");
    let from_gray = Transform::new(gray, lab, Intent::RelativeColorimetric, false).expect("gray to Lab");
    let decode = |o: [f32; 3]| [f64::from(o[0]) * 100.0, f64::from(o[1]) * 255.0 - 128.0, f64::from(o[2]) * 255.0 - 128.0];
    for step in 0..=16 {
        let v = step as f32 / 16.0;
        let (mut a, mut b) = ([0f32; 3], [0f32; 3]);
        from_rgb.eval(&[v, v, v], &mut a).expect("RGB to Lab");
        from_gray.eval(&[v], &mut b).expect("gray to Lab");
        assert!(math::delta_e76(decode(a), decode(b)) < 0.1, "{what}: gray {v} is {a:?} as RGB and {b:?} as gray");
    }
}

#[test]
/// Reduced RGBA previews use adapted RGB gray profiles or the compositor's sRGB fallback,
/// never a document's incompatible gray, CMYK or Lab profile.
fn reduced_native_profiles_follow_the_compositor_color_model() {
    use craft_cms::{Builtin, ColorSpace, Profile};
    use std::sync::Arc;

    let srgb = Builtin::Srgb.profile().to_bytes();
    let gray = Builtin::GrayGamma22.profile();
    let default_gray = Builtin::SGray.profile();
    // `Err` names the gray profile whose RGB view the previews carry.
    for (mode, own, expected) in [
        (ColorMode::Rgb, None, Ok(srgb.clone())),
        (ColorMode::Rgb, Some(Arc::new(vec![0; 128])), Ok(srgb.clone())),
        (ColorMode::Rgb, Some(gray.to_bytes()), Ok(srgb.clone())),
        (ColorMode::Grayscale, Some(gray.to_bytes()), Err(gray)),
        (ColorMode::Bitmap, Some(gray.to_bytes()), Err(gray)),
        (ColorMode::Duotone, Some(gray.to_bytes()), Err(gray)),
        (ColorMode::Grayscale, None, Err(default_gray)),
        (ColorMode::Cmyk, Some(Builtin::CoatedCmyk.profile().to_bytes()), Ok(srgb.clone())),
        (ColorMode::Lab, Some(Builtin::LabD50.profile().to_bytes()), Ok(srgb.clone())),
    ] {
        let mut d = Document::new("policy", Size::new(2, 1), mode, SampleType::U8);
        d.icc_profile = own;
        let bytes = export(&d, "policy.pcraft", &ExportOptions::default()).unwrap().bytes;
        let zip = ZipReader::new(&bytes).unwrap();
        for (name, side) in [("thumb.png", 256), ("composite/preview.png", 1024)] {
            let png = zip.read_by_name(name, usize::MAX).unwrap();
            let image = photocraft_codecs::decode(&png).unwrap();
            match &expected {
                Ok(bytes) => assert_eq!(image.icc.as_deref(), Some(bytes.as_slice()), "{mode:?}, {name}"),
                Err(gray) => assert_rgb_view_of_gray(image.icc.as_ref().unwrap(), gray, &format!("{mode:?}, {name}")),
            }
            assert_eq!(Profile::parse(image.icc.as_ref().unwrap()).unwrap().color_space, ColorSpace::Rgb);
            assert_eq!(image.to_rgba8(), photocraft_compose::thumbnail(&d, side).pixels);
        }
    }
}

#[test]
/// Default saves tag both reduced previews and omit the full PNG at every supported sample depth.
fn a_default_save_writes_the_bundle_without_the_full_composite() {
    for depth in SampleType::ALL {
        // Still spans several tiles and is wider than the 1024 px preview limit.
        let d = doc(1056, 320, depth);
        let bytes = export(&d, "a.pcraft", &ExportOptions::default()).expect("export").bytes;
        assert_eq!(photocraft_format::read_full_composite(&bytes).expect("manifest"), None, "{depth:?}");
        assert!(ZipReader::new(&bytes).expect("zip").find("composite/full.png").is_none(), "{depth:?}");
        // Native saves supply the profile of both reduced previews explicitly.
        let mut named = d.clone();
        named.name = "a.pcraft".into();
        let previews = photocraft_format::SaveOptions {
            thumbnail: Some(photocraft_compose::thumbnail(&named, 256)),
            composite: Some(photocraft_compose::thumbnail(&named, 1024)),
            preview_icc: Some(std::sync::Arc::new(photocraft_io::pcraft_full_composite_icc(&named))),
            ..Default::default()
        };
        assert!(bytes == photocraft_format::save_to_bytes(&named, &previews).expect("save"), "{depth:?}: the default save changed");
    }
}

#[test]
fn a_pcraft_save_writes_the_flattened_document_at_its_canvas_size() {
    for depth in SampleType::ALL {
        let d = doc(300, 200, depth);
        let bytes = export(&d, "a.pcraft", &on()).expect("export").bytes;
        let (size, pixels) = full_composite(&bytes);
        assert_eq!(size, (300, 200), "{depth:?}");
        assert!(pixels == flattened(&d), "{depth:?}: the full-size composite differs from the flattened document");
        assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 0), "{depth:?}: transparent pixels stay transparent");
        let mut saved = d.clone();
        saved.name = "a.pcraft".into();
        assert_eq!(photocraft_format::load_from_bytes(&bytes).expect("load"), saved, "{depth:?}");
    }
}

#[test]
fn a_document_larger_than_the_preview_keeps_its_full_size() {
    let d = doc(1500, 700, SampleType::U8);
    let bytes = export(&d, "a.pcraft", &on()).expect("export").bytes;
    let (size, pixels) = full_composite(&bytes);
    assert_eq!(size, (1500, 700));
    assert!(pixels == flattened(&d), "the full-size composite differs from the flattened document");
    let preview = ZipReader::new(&bytes).expect("zip").read_by_name("composite/preview.png", usize::MAX).expect("preview");
    assert_eq!(photocraft_codecs::decode(&preview).expect("png").dimensions(), (1024, 478));
}

#[test]
fn the_full_composite_carries_the_profile_of_its_pixels() {
    use craft_cms::{Builtin, ColorSpace, Profile};
    let full_icc = |d: &Document| {
        let bytes = export(d, "a.pcraft", &on()).expect("export").bytes;
        let png = ZipReader::new(&bytes).expect("zip").read_by_name("composite/full.png", usize::MAX).expect("entry");
        photocraft_codecs::decode(&png).expect("png").icc.expect("an embedded profile")
    };
    let srgb = Builtin::Srgb.profile().to_bytes().to_vec();
    let p3 = Builtin::DisplayP3.profile().to_bytes().to_vec();
    let mut d = doc(40, 30, SampleType::U8);
    d.icc_profile = Some(std::sync::Arc::new(p3.clone()));
    assert_eq!(full_icc(&d), p3, "the composite is in the document's RGB space");
    d.icc_profile = None;
    assert_eq!(full_icc(&d), srgb);
    // A CMYK document composites to sRGB: its CMYK profile does not describe the PNG.
    let mut cmyk = Document::new("cmyk", Size::new(40, 30), ColorMode::Cmyk, SampleType::U8);
    cmyk.icc_profile = Some(std::sync::Arc::new(Builtin::CoatedCmyk.profile().to_bytes().to_vec()));
    assert_eq!(full_icc(&cmyk), srgb);
    // A gray document's composite repeats its gray samples in R, G and B: the PNG carries its
    // gray curve as an RGB profile.
    let gray = Builtin::SGray.profile().clone();
    let mut g = Document::new("gray", Size::new(40, 30), ColorMode::Grayscale, SampleType::U8);
    g.icc_profile = Some(std::sync::Arc::new(gray.to_bytes().to_vec()));
    let tagged = Profile::parse(&full_icc(&g)).expect("profile");
    assert_eq!(tagged.color_space, ColorSpace::Rgb);
    assert_rgb_view_of_gray(&full_icc(&g), &gray, "full composite");
    // A linear gray profile keeps its curve in the RGB view.
    let mut linear = Builtin::GrayGamma22.profile().clone();
    linear.gray_trc = Some(craft_cms::Curve::Identity);
    let linear = linear.with_encoded_bytes();
    g.icc_profile = Some(std::sync::Arc::new(linear.to_bytes().to_vec()));
    assert_rgb_view_of_gray(&full_icc(&g), &linear, "linear full composite");
}

#[test]
fn a_canvas_past_the_render_limit_is_saved_without_it() {
    // 40000 x 30000 px is over the compositor's 2^30-pixel limit; the layers stay small.
    let mut d = doc(64, 64, SampleType::U8);
    d.size = Size::new(40_000, 30_000);
    assert!(photocraft_io::pcraft_full_composite(&d).is_none());
    let bytes = export(&d, "a.pcraft", &on()).expect("export").bytes;
    assert_eq!(photocraft_format::read_full_composite(&bytes).expect("manifest"), None);
    assert!(ZipReader::new(&bytes).expect("zip").find("composite/full.png").is_none());
}

#[test]
fn a_sparse_canvas_past_the_composite_memory_budget_is_saved_without_it() {
    // The layer data stays tiny; an 8193 x 8192 RGBA8 composite exceeds 256 MiB.
    let mut d = doc(64, 64, SampleType::U8);
    d.size = Size::new(8193, 8192);
    assert!(photocraft_io::pcraft_full_composite(&d).is_none());
    let bytes = export(&d, "a.pcraft", &on()).expect("export").bytes;
    assert_eq!(photocraft_format::read_full_composite(&bytes).expect("manifest"), None);
    assert!(ZipReader::new(&bytes).expect("zip").find("composite/full.png").is_none());
}
