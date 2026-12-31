//! Layer Comps to Files takes Include ICC Profile and the per-type options of its dialog (#13949): BMP and Targa depth,
//! JPEG and PDF quality, PDF encoding, TIFF compression, PNG transparency and interlacing, and PSD Maximize
//! Compatibility. Without them a script call writes what it wrote before; bad values are errors that write nothing,
//! except a `quality` out of range, which keeps the command's old behaviour and is clamped.

use super::*;
use photocraft_doc::Layer;
use photocraft_geom::Rect;

/// A transparent document with a red square layer and one comp that shows it.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, _| {
        let fmt = doc.pixel_format();
        let mut a = Layer::raster("Red", fmt);
        a.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 16), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        doc.layers.push(a);
        Ok(())
    })
    .unwrap();
    s.execute("layerComp.new", json!({"name": "Shown"})).unwrap();
    s
}

/// A directory made for one export and removed when dropped, also when an assertion panics.
struct OutDir(std::path::PathBuf);

impl Drop for OutDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new, empty directory. `create_dir` fails on a name that exists (one left by an interrupted run whose PID came
/// back), so the next name is tried and a directory this run didn't make is never written to or removed.
fn out_dir() -> OutDir {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("photocraft-comp-options-{}-{n}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return OutDir(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{}: {e}", dir.display()),
        }
    }
}

/// The run's result and the bytes of its one file, exported with `format` and the extra `options`.
fn export(format: &str, options: Value) -> (Value, Vec<u8>) {
    let dir = out_dir();
    let mut p = json!({"dir": dir.0.to_string_lossy(), "format": format});
    for (k, v) in options.as_object().unwrap() {
        p[k] = v.clone();
    }
    let r = session().execute("file.export.layerCompsToFiles", p).unwrap();
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{format}: {r}");
    let bytes = std::fs::read(files[0].as_str().unwrap()).unwrap();
    (r, bytes)
}

fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle)
}

/// The top-left pixel of a written file, read back and flattened.
fn corner(ext: &str, bytes: &[u8]) -> [f32; 4] {
    let doc = photocraft_io::import(&format!("x.{ext}"), bytes).unwrap().document;
    photocraft_compose::flatten(&doc).px[0]
}

/// Whether the file holds an ICC profile: the PNG `iCCP` chunk, the JPEG `ICC_PROFILE` marker, the PSD ICC resource
/// (1039) or the TIFF ICC tag (34675, little-endian).
fn has_icc(format: &str, bytes: &[u8]) -> bool {
    match format {
        "png24" | "png8" => contains(bytes, b"iCCP"),
        "jpg" => contains(bytes, b"ICC_PROFILE"),
        "psd" => contains(bytes, b"8BIM\x04\x0f"),
        "tiff" => {
            assert!(bytes.starts_with(b"II"), "a little-endian TIFF");
            contains(bytes, &[0x73, 0x87, 0x07, 0x00])
        }
        other => panic!("no ICC check for {other}"),
    }
}

#[test]
fn bmp_depth_24_fills_transparent_areas_white_and_32_keeps_alpha() {
    let bits = |bytes: &[u8]| u16::from_le_bytes([bytes[28], bytes[29]]);
    let (_, plain) = export("bmp", json!({}));
    assert_eq!(bits(&plain), 32, "no option: today's 32-bit BMP of a transparent comp");
    let (_, b24) = export("bmp", json!({"bmpBits": 24}));
    assert_eq!(bits(&b24), 24);
    assert_eq!(corner("bmp", &b24), [1.0, 1.0, 1.0, 1.0], "transparent areas are white");
    let (_, b32) = export("bmp", json!({"bmpBits": 32}));
    assert_eq!(bits(&b32), 32);
}

#[test]
fn targa_depth_24_fills_transparent_areas_white() {
    let (_, t24) = export("tga", json!({"tgaBits": 24}));
    assert_eq!(t24[16], 24, "24 bits per pixel");
    assert_eq!(corner("tga", &t24), [1.0, 1.0, 1.0, 1.0]);
    let (_, t32) = export("tga", json!({"tgaBits": 32}));
    assert_eq!(t32[16], 32);
}

#[test]
fn png_transparency_off_composites_over_white() {
    for format in ["png24", "png8"] {
        let (_, kept) = export(format, json!({"transparency": true}));
        assert_eq!(corner("png", &kept)[3], 0.0, "{format}: transparency on keeps alpha 0");
        let (_, white) = export(format, json!({"transparency": false}));
        assert_eq!(corner("png", &white), [1.0, 1.0, 1.0, 1.0], "{format}: transparency off is white");
    }
    let (_, png24) = export("png24", json!({"transparency": false}));
    assert_eq!(png24[25], 2, "an opaque PNG-24 is RGB without alpha");
}

#[test]
fn png_interlaced_sets_the_interlace_flag() {
    let (_, plain) = export("png24", json!({}));
    assert_eq!(plain[28], 0);
    let (r, laced) = export("png24", json!({"pngInterlaced": true}));
    assert_eq!(laced[28], 1, "Adam7");
    assert!(!r["warnings"].to_string().contains("interlac"), "interlaced as asked: {r}");
    // PNG-8 has no interlacing writer: the file is written without and the run says so.
    let (r, png8) = export("png8", json!({"pngInterlaced": true}));
    assert_eq!(png8[28], 0);
    assert!(r["warnings"][0].as_str().unwrap().contains("without interlacing"), "{r}");
}

#[test]
fn include_icc_profile_off_embeds_none_and_on_embeds_one_in_every_type_that_holds_one() {
    for format in ["png24", "png8", "jpg", "psd", "tiff"] {
        let (_, on) = export(format, json!({"iccProfile": true}));
        assert!(has_icc(format, &on), "{format}: on embeds a profile");
        let (_, off) = export(format, json!({"iccProfile": false}));
        assert!(!has_icc(format, &off), "{format}: off embeds none");
    }
    // Without the option, as before: flat files embed a profile, the PSD of an untagged document none.
    let (_, png) = export("png24", json!({}));
    assert!(has_icc("png24", &png));
    let (_, psd) = export("psd", json!({}));
    assert!(!has_icc("psd", &psd));
    let (_, png8) = export("png8", json!({}));
    assert!(!has_icc("png8", &png8));
    // An untagged document's lossless PDF page gets the working profile only when asked.
    for encoding in ["zip", "jpeg"] {
        for (on, held) in [(true, true), (false, false)] {
            let (r, pdf) = export("pdf", json!({"encoding": encoding, "iccProfile": on}));
            assert_eq!(contains(&pdf, b"/ICCBased"), held, "{encoding}, iccProfile {on}");
            assert!(!r["warnings"].to_string().contains("ICC"), "{encoding}, iccProfile {on}: {r}");
        }
    }
}

#[test]
fn tiff_compression_reaches_the_file() {
    // The Compression tag (259) as a SHORT with one value: 1 none, 5 LZW, 8 Deflate (ZIP).
    let tag = |value: u8| [0x03, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, value, 0x00];
    for (compression, value) in [("none", 1), ("lzw", 5), ("zip", 8)] {
        let (_, bytes) = export("tiff", json!({"tiffCompression": compression, "tiffLayers": false}));
        assert!(contains(&bytes, &tag(value)), "{compression}");
    }
}

#[test]
fn jpeg_quality_reaches_the_file() {
    let (_, low) = export("jpg", json!({"quality": 0}));
    let (_, high) = export("jpg", json!({"quality": 12}));
    assert!(low.len() < high.len(), "quality 0 ({}) is smaller than 12 ({})", low.len(), high.len());
}

/// The JPEG image data in `bytes` (a JPEG file or a PDF with one JPEG page): the quantisation tables through the end
/// of the image, which the quality decides. The XMP dates before it differ from run to run.
fn jpeg_data(bytes: &[u8]) -> &[u8] {
    let start = bytes.windows(2).position(|w| w == [0xFF, 0xDB]).expect("a quantisation table");
    let end = bytes.windows(2).rposition(|w| w == [0xFF, 0xD9]).expect("an end of image");
    &bytes[start..end]
}

#[test]
fn quality_out_of_range_is_clamped_and_a_non_number_is_an_error() {
    // As before #13949, 99 is clamped to 12 and writes the file. Quality as text is an error that writes nothing (#13949).
    for (format, options) in [("jpg", json!({})), ("pdf", json!({"encoding": "jpeg"}))] {
        let with = |quality: Option<Value>| {
            let mut o = options.clone();
            if let Some(q) = quality {
                o["quality"] = q;
            }
            export(format, o).1
        };
        let twelve = with(Some(json!(12)));
        let clamped = with(Some(json!(99)));
        assert!(jpeg_data(&clamped) == jpeg_data(&twelve), "{format}: 99 writes what 12 writes");
        let default = with(None);
        assert!(jpeg_data(&twelve) != jpeg_data(&default), "{format}: the default is not 12");
        for bad in [json!("abc"), json!(true), json!([8])] {
            let dir = out_dir();
            let mut p = options.clone();
            p["dir"] = json!(dir.0.to_string_lossy());
            p["format"] = json!(format);
            p["quality"] = bad.clone();
            let r = session().execute("file.export.layerCompsToFiles", p);
            assert!(r.is_err(), "{format}: quality {bad} is refused");
            assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0, "{format}: quality {bad} writes nothing");
        }
    }
}

#[test]
fn pdf_encoding_jpeg_writes_a_jpeg_page_and_zip_the_lossless_one() {
    let (_, plain) = export("pdf", json!({}));
    assert!(!contains(&plain, b"/DCTDecode"), "no option: the lossless page, as before");
    let (_, zip) = export("pdf", json!({"encoding": "zip"}));
    assert!(!contains(&zip, b"/DCTDecode") && contains(&zip, b"/FlateDecode"));
    let (_, low) = export("pdf", json!({"encoding": "jpeg", "quality": 0}));
    let (_, high) = export("pdf", json!({"encoding": "jpeg", "quality": 12}));
    assert!(contains(&low, b"/DCTDecode") && low.starts_with(b"%PDF-"));
    assert!(low.len() < high.len(), "the quality reaches the page");
}

#[test]
fn psd_maximize_compatibility_reaches_the_file() {
    let (_, on) = export("psd", json!({"maximizeCompatibility": true}));
    let (_, off) = export("psd", json!({"maximizeCompatibility": false}));
    assert_ne!(on, off);
}

#[test]
fn bad_option_values_are_errors_that_write_nothing() {
    for (key, value) in [
        ("tiffCompression", json!("lzma")),
        ("tiffCompression", json!("jpeg")),
        ("bmpBits", json!(17)),
        ("bmpBits", json!(16)),
        ("tgaBits", json!(17)),
        ("iccProfile", json!("yes")),
        ("transparency", json!(1)),
        ("pngInterlaced", json!("no")),
        ("encoding", json!("gif")),
        ("encoding", json!(1)),
        ("maximizeCompatibility", json!("on")),
        // An option of Artboards to Files only.
        ("preserveArtboard", json!(false)),
    ] {
        let dir = out_dir();
        let r = session().execute("file.export.layerCompsToFiles", json!({"dir": dir.0.to_string_lossy(), "format": "png24", key: value.clone()}));
        assert!(r.is_err(), "{key}: {value} is refused");
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0, "{key}: {value} writes nothing");
    }
}

/// What a run warns, for `format` with `options`, over `s`.
fn warnings_of(mut s: Session, format: &str, options: Value) -> Vec<String> {
    let dir = out_dir();
    let mut p = json!({"dir": dir.0.to_string_lossy(), "format": format});
    for (k, v) in options.as_object().unwrap() {
        p[k] = v.clone();
    }
    let r = s.execute("file.export.layerCompsToFiles", p).unwrap();
    r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_owned()).collect()
}

/// The page of a PDF with JPEG encoding holds no spot plates: the run says so. A run whose file holds everything asked
/// for, the profile included, says nothing.
#[test]
fn a_pdf_jpeg_page_without_the_spot_plates_says_so() {
    let has = |w: &[String], text: &str| w.iter().any(|w| w.contains(text));
    for (format, options) in [("pdf", json!({"encoding": "jpeg"})), ("png8", json!({}))] {
        for icc in [json!(null), json!(true), json!(false)] {
            let mut options = options.clone();
            options["iccProfile"] = icc.clone();
            assert_eq!(warnings_of(session(), format, options), Vec::<String>::new(), "{format}, iccProfile {icc}");
        }
    }
    let spotted = || {
        let mut s = session();
        s.execute("channel.newSpot", json!({"name": "Varnish", "color": "#ffffff"})).unwrap();
        s
    };
    assert!(has(&warnings_of(spotted(), "pdf", json!({"encoding": "jpeg"})), "spot channels not written"));
    assert_eq!(warnings_of(session(), "pdf", json!({"encoding": "jpeg"})), Vec::<String>::new(), "no spot channel, nothing said");
}

/// PNG-24 passes on its encoder's warnings: a PNG too big to hold whole is written without interlacing, and says so.
#[test]
fn png24_reports_the_encoders_warnings() {
    let mut s = crate::session();
    // 32-bit RGBA past 256 MiB of pixels: the PNG is written a band of rows at a time.
    s.execute("file.new", json!({"width": 4200, "height": 4000, "depth": 32, "background": "transparent"})).unwrap();
    s.execute("layerComp.new", json!({"name": "Big"})).unwrap();
    let w = warnings_of(s, "png24", json!({"pngInterlaced": true}));
    assert!(w.iter().any(|w| w.contains("without interlacing")), "{w:?}");
}

/// The JPEG of the one page of a PDF with JPEG encoding.
fn pdf_jpeg(pdf: &[u8]) -> &[u8] {
    let at = pdf.windows(10).position(|w| w == b"/DCTDecode").expect("a JPEG page");
    let start = at + pdf[at..].windows(7).position(|w| w == b"stream\n").expect("its stream") + 7;
    let end = start + pdf[start..].windows(10).position(|w| w == b"\nendstream").expect("its end");
    &pdf[start..end]
}

/// The profile of a PDF's ICCBased colour space, `None` for a page without one.
fn pdf_icc(pdf: &[u8]) -> Option<&[u8]> {
    let find = |from: usize, needle: &[u8]| pdf[from..].windows(needle.len()).position(|w| w == needle).map(|i| from + i);
    let at = find(0, b"/ICCBased ")? + 10;
    let digits = pdf[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    let object = find(0, &[&b"\n"[..], &pdf[at..at + digits], b" 0 obj\n"].concat()).expect("the profile's object");
    let start = find(object, b"stream\n").expect("its stream") + 7;
    Some(&pdf[start..find(start, b"\nendstream").expect("its end")])
}

/// Without a profile a PDF page with JPEG encoding is untagged DeviceRGB, read as sRGB: a comp of a Display P3 document
/// is converted to sRGB first, so its colours keep their look. With Include ICC Profile it keeps its own samples and the
/// PDF holds the document's profile. An untagged document's samples are written as they are.
#[test]
fn a_pdf_jpeg_page_holds_the_profile_of_its_samples_or_srgb_samples() {
    const P3: [f32; 3] = [0.6, 0.4, 0.2];
    let centre = |profile: Option<&str>, options: Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
        if let Some(profile) = profile {
            s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
        }
        s.edit("fill", |doc, _| {
            let fmt = doc.pixel_format();
            let mut a = Layer::raster("Colour", fmt);
            a.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 24), &photocraft_raster::from_rgba(&fmt, [P3[0], P3[1], P3[2], 1.0]));
            doc.layers.push(a);
            Ok(())
        })
        .unwrap();
        s.execute("layerComp.new", json!({"name": "Shown"})).unwrap();
        let dir = out_dir();
        let mut p = json!({"dir": dir.0.to_string_lossy(), "format": "pdf", "encoding": "jpeg", "quality": 12});
        for (k, v) in options.as_object().unwrap() {
            p[k] = v.clone();
        }
        let r = s.execute("file.export.layerCompsToFiles", p).unwrap();
        let pdf = std::fs::read(r["files"][0].as_str().unwrap()).unwrap();
        let jpeg = pdf_jpeg(&pdf);
        let doc = photocraft_io::import("page.jpg", jpeg).unwrap().document;
        let px = photocraft_compose::flatten(&doc).px[12 * 32 + 16];
        assert!(!contains(jpeg, b"ICC_PROFILE"), "the PDF holds the profile, not the page's JPEG");
        ([px[0], px[1], px[2]], pdf_icc(&pdf).map(<[u8]>::to_vec))
    };
    let near = |a: [f32; 3], b: [f32; 3], tol: f32| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol);
    let p3 = craft_cms::Builtin::DisplayP3.profile();
    let to_srgb = craft_cms::cached(p3, craft_cms::Builtin::Srgb.profile(), craft_cms::TransformOptions::default()).unwrap();
    let mut srgb = [0.0f32; 16];
    to_srgb.eval(&P3, &mut srgb).unwrap();
    let srgb = [srgb[0], srgb[1], srgb[2]];
    assert!(!near(srgb, P3, 0.03), "the colour differs between the spaces: {srgb:?}");
    for options in [json!({}), json!({"iccProfile": false})] {
        let (got, p3_icc) = centre(Some("display-p3"), options.clone());
        assert!(near(got, srgb, 0.015), "{options}: P3 {P3:?} written as sRGB {srgb:?}, got {got:?}");
        let (got, untagged_icc) = centre(None, options.clone());
        assert!(near(got, P3, 0.015), "{options}: an untagged document's samples are kept, got {got:?}");
        assert!(p3_icc.is_none() && untagged_icc.is_none(), "{options}: no profile");
    }
    let (got, icc) = centre(Some("display-p3"), json!({"iccProfile": true}));
    assert!(near(got, P3, 0.015), "the document's own samples, got {got:?}");
    let icc = craft_cms::Profile::parse(&icc.expect("a profile")).unwrap();
    assert!(icc.same_colors(p3), "the document's profile");
    let (got, icc) = centre(None, json!({"iccProfile": true}));
    assert!(near(got, P3, 0.015) && icc.is_some(), "an untagged document's samples with the working profile, got {got:?}");
}

/// A 32-bit document can hold infinite samples. On the page converted to sRGB one reads as a sample of the largest half
/// float does, with its sign: a pixel that is `+inf` in every channel is white, as a 4.0 one is, and a pixel with one
/// `+inf` or `-inf` channel has the colour a very large or very negative sample gives there.
#[test]
fn a_pdf_jpeg_page_converted_to_srgb_reads_an_infinite_sample_as_a_very_large_one() {
    const INF: f32 = f32::INFINITY;
    let centre = |rgb: [f32; 3]| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 24, "depth": 32, "background": "transparent"})).unwrap();
        s.execute("edit.assignProfile", json!({"profile": "aces-cg"})).unwrap();
        s.edit("fill", |doc, _| {
            let fmt = doc.pixel_format();
            let mut a = Layer::raster("Samples", fmt);
            a.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 24), &photocraft_raster::from_rgba(&fmt, [rgb[0], rgb[1], rgb[2], 1.0]));
            doc.layers.push(a);
            Ok(())
        })
        .unwrap();
        s.execute("layerComp.new", json!({"name": "Shown"})).unwrap();
        let dir = out_dir();
        let r =
            s.execute("file.export.layerCompsToFiles", json!({"dir": dir.0.to_string_lossy(), "format": "pdf", "encoding": "jpeg", "quality": 12})).unwrap();
        let pdf = std::fs::read(r["files"][0].as_str().unwrap()).unwrap();
        let doc = photocraft_io::import("page.jpg", pdf_jpeg(&pdf)).unwrap().document;
        let px = photocraft_compose::flatten(&doc).px[12 * 32 + 16];
        [px[0], px[1], px[2]]
    };
    for (infinite, finite) in [([INF; 3], [4.0; 3]), ([INF, 0.2, 0.2], [1.0e6, 0.2, 0.2]), ([-INF, 0.2, 0.2], [-1.0e6, 0.2, 0.2])] {
        let (got, want) = (centre(infinite), centre(finite));
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 0.015), "{infinite:?} reads {got:?}, {finite:?} reads {want:?}");
    }
}

/// A PNG-8 with Include ICC Profile keeps a Display P3 document's own colours and holds its profile, as PNG-24 does.
#[test]
fn a_png8_with_the_profile_keeps_the_documents_colours() {
    let mut s = session();
    s.execute("edit.assignProfile", json!({"profile": "display-p3"})).unwrap();
    let dir = out_dir();
    let r = s.execute("file.export.layerCompsToFiles", json!({"dir": dir.0.to_string_lossy(), "format": "png8", "iccProfile": true})).unwrap();
    let doc = photocraft_io::import("x.png", &std::fs::read(r["files"][0].as_str().unwrap()).unwrap()).unwrap().document;
    let profile = craft_cms::Profile::parse(doc.icc_profile.as_ref().expect("a profile")).unwrap();
    assert!(profile.same_colors(craft_cms::Builtin::DisplayP3.profile()));
    let red = photocraft_compose::flatten(&doc).px[10 * 32 + 10];
    assert!(red[0] > 0.99 && red[1] < 0.01 && red[2] < 0.01, "the document's own red, got {red:?}");
}

/// CodeRabbit on #22334: a Duotone comp written as a PDF with JPEG encoding shows its inks, as the flat exporter does,
/// not the grey samples the document stores, and says it was written as RGB.
#[test]
fn a_duotone_pdf_jpeg_page_shows_the_inks() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": "gray", "depth": 8, "background": "white"})).unwrap();
    s.edit("grey", |doc, _| {
        let fmt = doc.pixel_format();
        let mut a = Layer::raster("Grey", fmt);
        a.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 24), &photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]));
        doc.layers.push(a);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.duotone", json!({"type": "duotone", "inks": [{"name": "Black", "color": "#000000"}, {"name": "Orange", "color": "#ff8000"}]}))
        .unwrap();
    s.execute("layerComp.new", json!({"name": "Inked"})).unwrap();
    let dir = out_dir();
    let r = s.execute("file.export.layerCompsToFiles", json!({"dir": dir.0.to_string_lossy(), "format": "pdf", "encoding": "jpeg", "quality": 12})).unwrap();
    let pdf = std::fs::read(r["files"][0].as_str().unwrap()).unwrap();
    let doc = photocraft_io::import("page.jpg", pdf_jpeg(&pdf)).unwrap().document;
    let px = photocraft_compose::flatten(&doc).px[12 * 32 + 16];
    assert!(px[0] - px[2] > 0.1, "the orange ink tints the page, got {px:?}");
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.contains("Duotone (2 inks) written as RGB")), "{warnings:?}");
}

/// The JPEG page is one 8-bit RGB page, so a comp it would change is written as with ZIP encoding, and the run says so.
/// A CMYK comp keeps its four channels and its profile.
#[test]
fn a_cmyk_comp_with_jpeg_encoding_keeps_its_colours_and_profile() {
    let mut s = session();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    let profile = s.active().unwrap().doc.icc_profile.clone().expect("a CMYK profile");
    let dir = out_dir();
    let r =
        s.execute("file.export.layerCompsToFiles", json!({"dir": dir.0.to_string_lossy(), "format": "pdf", "encoding": "jpeg", "iccProfile": true})).unwrap();
    let pdf = std::fs::read(r["files"][0].as_str().unwrap()).unwrap();
    assert!(!contains(&pdf, b"/DCTDecode") && contains(&pdf, b"/N 4 /Alternate"), "a CMYK page");
    // The PDF writer compresses its streams; the JPEG page writer doesn't.
    let mut icc = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(pdf_icc(&pdf).expect("a profile")), &mut icc).unwrap();
    assert!(icc == *profile, "the document's profile");
    assert!(r["warnings"].to_string().contains("ZIP encoding"), "{r}");
}

#[test]
fn an_artboard_comp_with_jpeg_encoding_keeps_its_pages() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 24})).unwrap();
    for x in [0, 32] {
        s.execute("layer.new.artboard", json!({"x": x, "y": 0, "width": 24, "height": 24})).unwrap();
    }
    s.execute("layerComp.new", json!({"name": "Boards"})).unwrap();
    let dir = out_dir();
    let r = s.execute("file.export.layerCompsToFiles", json!({"dir": dir.0.to_string_lossy(), "format": "pdf", "encoding": "jpeg"})).unwrap();
    let pdf = std::fs::read(r["files"][0].as_str().unwrap()).unwrap();
    assert_eq!(pdf.windows(14).filter(|w| *w == b"/Subtype /Imag").count(), 2, "one page image for each artboard");
    assert!(r["warnings"].to_string().contains("ZIP encoding"), "{r}");
}
