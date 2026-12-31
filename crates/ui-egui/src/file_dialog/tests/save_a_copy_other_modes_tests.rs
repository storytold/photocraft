//! Save a Copy's types outside RGB/8, RGB/32 and CMYK/8 (#30987): each measured mode and depth
//! offers PSD, PSB, PhotoCraft and the reference application's types PhotoCraft can write, plus
//! PhotoCraft's own types where they hold the image unconverted. Duotone and Multichannel were
//! not measured and keep every type.

use super::*;
use photocraft_color::{ColorMode, SampleType};

/// Every save type in the catalogue order: what an unmeasured mode is offered.
fn catalogue() -> Vec<String> {
    photocraft_engine::prefs::save_formats::SAVE_FILTERS.iter().map(|(_, exts)| exts[0].to_string()).filter(|id| id != "wbmp").collect()
}

/// The type IDs the Save a Copy picker lists for a document of `mode` and `depth`.
fn listed(mode: ColorMode, depth: SampleType) -> Vec<String> {
    save_request("document", "Sample.psd", SaveCopyFormats::for_document(mode, depth), None).filters.into_iter().map(|f| f.extensions[0].clone()).collect()
}

fn offered(files: &ScriptedFiles) -> Vec<String> {
    last_request(files).filters.into_iter().map(|f| f.extensions[0].clone()).collect()
}

/// The type IDs Save a Copy offers the active document, through the menu.
fn save_copy_types(app: &mut PhotocraftApp, files: &ScriptedFiles) -> Vec<String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, "file.saveACopy", json!({})).unwrap();
    let types = offered(files);
    cancel(files);
    app.poll_file_dialog();
    types
}

fn new_document(app: &mut PhotocraftApp, mode: &str, depth: u8) {
    app.run("file.new", json!({"width": 4, "height": 4, "name": "Sample", "mode": mode, "depth": depth, "background": "white"})).unwrap();
}

/// The issue's table, one row per mode and depth, in the catalogue order. JPEG XL is left out of
/// Grayscale/32 as the issue asks; DDS, DPX, FITS and OpenRaster are PhotoCraft's own.
const ROWS: &[(ColorMode, SampleType, &[&str])] = &[
    (ColorMode::Rgb, SampleType::U16, &["psd", "psb", "pcraft", "iff", "cin", "dpx", "fits", "jpg", "jxl", "pnm", "ora", "pdf", "png", "tif", "webp"]),
    (
        ColorMode::Grayscale,
        SampleType::U8,
        &["psd", "psb", "pcraft", "iff", "bmp", "dds", "dpx", "fits", "gif", "jpg", "jxl", "pnm", "pdf", "png", "tga", "tif"],
    ),
    (ColorMode::Grayscale, SampleType::U16, &["psd", "psb", "pcraft", "dpx", "fits", "gif", "jpg", "jxl", "pnm", "pdf", "png", "tif"]),
    (ColorMode::Grayscale, SampleType::F32, &["psd", "psb", "pcraft", "fits", "gif", "pnm", "tif"]),
    (ColorMode::Cmyk, SampleType::U16, &["psd", "psb", "pcraft", "jpg", "pdf", "tif"]),
    (ColorMode::Lab, SampleType::U8, &["psd", "psb", "pcraft", "pdf", "tif"]),
    (ColorMode::Lab, SampleType::U16, &["psd", "psb", "pcraft", "pdf", "tif"]),
    (ColorMode::Indexed, SampleType::U8, &["psd", "psb", "pcraft", "iff", "bmp", "gif", "pdf", "png", "tga", "tif"]),
    (ColorMode::Bitmap, SampleType::U8, &["psd", "psb", "pcraft", "iff", "bmp", "gif", "pnm", "pdf", "png", "tif", "wbmp"]),
];

#[test]
fn each_measured_mode_and_depth_offers_exactly_its_types() {
    for (mode, depth, expected) in ROWS {
        assert_eq!(listed(*mode, *depth), *expected, "{mode:?}/{depth:?}");
    }
}

#[test]
fn the_three_existing_lists_stay_as_they_were() {
    let mut rgb8 = catalogue();
    rgb8.retain(|ext| !matches!(ext.as_str(), "cin" | "exr" | "hdr"));
    assert_eq!(listed(ColorMode::Rgb, SampleType::U8), rgb8);
    assert_eq!(listed(ColorMode::Rgb, SampleType::F32), ["psd", "psb", "pcraft", "fits", "pnm", "exr", "hdr", "tif"]);
    assert_eq!(listed(ColorMode::Cmyk, SampleType::U8), ["psd", "psb", "pcraft", "jpg", "pdf", "tif"]);
}

#[test]
fn cineon_radiance_and_openexr_stay_in_their_own_depths() {
    for (mode, depth, _) in ROWS {
        let types = listed(*mode, *depth);
        assert_eq!(types.iter().any(|ext| ext == "cin"), (*mode, *depth) == (ColorMode::Rgb, SampleType::U16), "{mode:?}/{depth:?}");
        assert!(!types.iter().any(|ext| ext == "exr" || ext == "hdr"), "{mode:?}/{depth:?}: {types:?}");
    }
}

#[test]
fn jpeg_xl_stays_out_of_grayscale_32() {
    assert!(!listed(ColorMode::Grayscale, SampleType::F32).iter().any(|ext| ext == "jxl"));
}

/// PhotoCraft's own types are listed exactly where their writer stores the mode and depth as they
/// are: by the codec's capabilities for DDS, DPX, FITS and ICO, and for OpenRaster, whose writer
/// stores 8- and 16-bit RGB layers (Grayscale becomes RGB, 32-bit becomes 16-bit).
#[test]
fn own_types_follow_what_their_writers_hold() {
    use photocraft_codecs::{ChannelLayout as L, SampleType as S};
    for (mode, depth, _) in ROWS {
        let types = listed(*mode, *depth);
        let layout = match mode {
            ColorMode::Rgb => Some(L::Rgb),
            ColorMode::Grayscale => Some(L::Gray),
            ColorMode::Cmyk => Some(L::Cmyk),
            ColorMode::Lab => Some(L::Lab),
            _ => None,
        };
        let sample = match depth {
            SampleType::U8 => S::U8,
            SampleType::U16 => S::U16,
            _ => S::F32,
        };
        for id in ["dds", "dpx", "fits", "ico"] {
            let caps = photocraft_codecs::from_extension(id).unwrap().caps();
            let holds = caps.write && layout.is_some_and(|l| caps.layouts.contains(&l)) && caps.depths.contains(&sample);
            assert_eq!(types.iter().any(|ext| ext == id), holds, "{id} in {mode:?}/{depth:?}");
        }
        let ora = *mode == ColorMode::Rgb && matches!(depth, SampleType::U8 | SampleType::U16);
        assert_eq!(types.iter().any(|ext| ext == "ora"), ora, "ora in {mode:?}/{depth:?}");
    }
}

/// Makes the active document of one case.
type MakeDocument = fn(&mut PhotocraftApp);

#[test]
fn documents_in_measured_modes_get_their_lists_through_the_menu() {
    let (mut app, files, _) = app();
    let cases: [(&str, MakeDocument, ColorMode, SampleType); 5] = [
        ("Grayscale/32", |app| new_document(app, "gray", 32), ColorMode::Grayscale, SampleType::F32),
        ("Lab/16", |app| new_document(app, "lab", 16), ColorMode::Lab, SampleType::U16),
        ("CMYK/16", |app| new_document(app, "cmyk", 16), ColorMode::Cmyk, SampleType::U16),
        (
            "Indexed Color",
            |app| {
                new_document(app, "rgb", 8);
                app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
            },
            ColorMode::Indexed,
            SampleType::U8,
        ),
        ("Bitmap", |app| new_document(app, "bitmap", 1), ColorMode::Bitmap, SampleType::U8),
    ];
    for (label, make, mode, depth) in cases {
        make(&mut app);
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.mode, mode, "{label}");
        let expected = ROWS.iter().find(|(m, d, _)| *m == mode && *d == depth).unwrap().2;
        assert_eq!(save_copy_types(&mut app, &files), expected, "{label}");
    }
}

#[test]
fn an_indexed_document_starts_on_psd() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "rgb", 8);
    app.run("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    assert_eq!(asked_save(&files), "Sample.psd");
}

#[test]
fn a_typed_type_outside_the_list_is_refused_with_todays_message() {
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "lab", 8);
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&files, chose("/pics/copy.JPG"));
    app.poll_file_dialog();
    assert!(app.ui.status_error, "the user gets an error for an unavailable format");
    assert_eq!(app.ui.status, "Choose a file type that supports this document's colour mode and bit depth.");
    assert!(!app.dialog_open(), "there is no JPEG Options prompt");
    assert!(written.borrow().is_empty());

    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&files, chose("/pics/copy.PSB"));
    app.poll_file_dialog();
    assert_eq!(*written.borrow(), ["/pics/copy.PSB"]);
}

#[test]
fn a_typed_alias_of_an_own_type_reaches_the_writer() {
    let (mut app, files, written) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "gray", 16);
    menus::invoke(&mut app, &ctx, "file.saveACopy", json!({})).unwrap();
    answer(&files, chose("/pics/copy.FTS"));
    app.poll_file_dialog();
    assert_eq!(*written.borrow(), ["/pics/copy.FTS"]);
}

/// Not measured: Duotone keeps every type, as before #30987.
#[test]
fn duotone_keeps_every_type() {
    let (mut app, files, _) = app();
    new_document(&mut app, "gray", 8);
    app.run("image.mode.duotone", json!({"type": "duotone", "inks": [{"name": "Black"}, {"name": "Orange", "color": "#ff8000"}]})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Duotone);
    assert_eq!(save_copy_types(&mut app, &files), catalogue(), "Duotone/8");
    app.run("image.mode.bits16", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.depth, SampleType::U16);
    assert_eq!(save_copy_types(&mut app, &files), catalogue(), "Duotone/16");
}

/// Not measured: CMYK/32 and Lab/32 are not in the issue's table, so they keep every type, as
/// before #30987.
#[test]
fn cmyk_and_lab_32_keep_every_type() {
    assert_eq!(listed(ColorMode::Cmyk, SampleType::F32), catalogue(), "CMYK/32");
    assert_eq!(listed(ColorMode::Lab, SampleType::F32), catalogue(), "Lab/32");
}

/// Not measured: a Multichannel document that did not come from RGB keeps every type. The
/// document doesn't record where it came from, so one made from RGB keeps them too.
#[test]
fn multichannel_keeps_every_type() {
    let (mut app, files, _) = app();
    for mode in ["cmyk", "lab", "gray", "rgb"] {
        new_document(&mut app, mode, 8);
        app.run("image.mode.multichannel", json!({})).unwrap();
        assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Multichannel, "from {mode}");
        assert_eq!(save_copy_types(&mut app, &files), catalogue(), "Multichannel from {mode}");
    }
}

#[test]
fn save_as_is_unchanged_by_the_copy_lists() {
    let (mut app, files, _) = app();
    let ctx = app.ctx().clone();
    new_document(&mut app, "lab", 8);
    menus::invoke(&mut app, &ctx, "file.saveAs", json!({})).unwrap();
    let save_as = offered(&files);
    cancel(&files);
    app.poll_file_dialog();
    // Save As follows its own list (#26060), which keeps the whole document.
    let expected: Vec<String> = catalogue().into_iter().filter(|id| crate::file_dialog::save_as_keeps(&app.session.active().unwrap().doc, id)).collect();
    assert_eq!(save_as, expected);
}

/// #30977: Wireless Bitmap is in Bitmap mode's list and in no other: not in the lists of the
/// other measured modes and depths, nor in the three older ones, nor in the lists of the modes
/// that keep every type, nor in Save As.
#[test]
fn wireless_bitmap_is_offered_for_bitmap_mode_only() {
    assert!(listed(ColorMode::Bitmap, SampleType::U8).contains(&"wbmp".to_string()));
    for (mode, depth) in [
        (ColorMode::Rgb, SampleType::U8),
        (ColorMode::Rgb, SampleType::U16),
        (ColorMode::Rgb, SampleType::F32),
        (ColorMode::Grayscale, SampleType::U8),
        (ColorMode::Grayscale, SampleType::U16),
        (ColorMode::Grayscale, SampleType::F32),
        (ColorMode::Cmyk, SampleType::U8),
        (ColorMode::Cmyk, SampleType::U16),
        (ColorMode::Cmyk, SampleType::F32),
        (ColorMode::Lab, SampleType::U8),
        (ColorMode::Lab, SampleType::U16),
        (ColorMode::Lab, SampleType::F32),
        (ColorMode::Indexed, SampleType::U8),
        (ColorMode::Multichannel, SampleType::U8),
        (ColorMode::Duotone, SampleType::U8),
    ] {
        assert!(!listed(mode, depth).contains(&"wbmp".to_string()), "{mode:?}/{depth:?}");
    }
    let save_as: Vec<String> = save_request("document", "Sample.psd", None, None).filters.into_iter().map(|f| f.extensions[0].clone()).collect();
    assert!(!save_as.contains(&"wbmp".to_string()), "Save As");
}
