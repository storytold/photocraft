#[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
#[path = "tests/ipp_fixture.rs"]
mod ipp_fixture;

use super::*;
use photocraft_doc::{Knot, NamedPath, Path, Subpath};

/// The threads of this process that waited for the spooler lock, once per wait.
static SPOOLER_WAITS: std::sync::Mutex<Vec<std::thread::ThreadId>> = std::sync::Mutex::new(Vec::new());
/// The holder `hold_spooler` started, released by the first wait for the lock.
static ON_SPOOLER_WAIT: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> = std::sync::Mutex::new(None);

/// Called by `with_spooler` before it waits for the lock held by another thread. It records the
/// waiting thread and releases the holder `hold_spooler` started, so a call that waits returns and
/// the test fails on the record.
pub(super) fn spooler_waited() {
    SPOOLER_WAITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(std::thread::current().id());
    if let Some(release) = ON_SPOOLER_WAIT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() {
        let _ = release.send(());
    }
}

/// How many times this thread has waited for the spooler lock.
fn spooler_waits() -> usize {
    let me = std::thread::current().id();
    SPOOLER_WAITS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().filter(|&&t| t == me).count()
}

/// Holds the spooler lock on another thread until the returned sender is used, or until a thread
/// waits for the lock. Returns once the lock is held.
fn hold_spooler() -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (held_tx, held) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    *ON_SPOOLER_WAIT.lock().unwrap() = Some(release.clone());
    let holder = std::thread::spawn(move || {
        with_spooler(|| {
            held_tx.send(()).unwrap();
            let _ = released.recv();
        });
    });
    held.recv().unwrap();
    (release, holder)
}

/// Compares signed-offset layout with actual PDF image operators and whole-page mirroring
/// across scale/fit/orientation cases, while checking the source document stays unchanged.
#[test]
fn negative_print_positions_match_pdf_without_changing_the_document() {
    let dir = tmp("negative-position");
    for (scale, fit, landscape, mirrored) in
        [(100.0, false, false, false), (175.0, false, true, false), (50.0, true, false, false), (100.0, false, false, true)]
    {
        let mut s = session("rgb", 8);
        let before = s.active().unwrap().doc.clone();
        let revision = s.active().unwrap().revision;
        let path = format!("{dir}/{scale}-{fit}-{landscape}-{mirrored}.pdf");
        let p = json!({"paper": "a4", "center": false, "left": -0.5, "top": -0.25,
            "scale": scale, "scaleToFit": fit, "orientation": if landscape {"landscape"} else {"portrait"},
            "emulsionDown": mirrored, "output": path, "send": false, "dryRun": true});
        let preview = layout(&before, &p, "file.print").unwrap();
        let (x, y, w, h) = preview.rect;
        assert_eq!(x, -36.0);
        assert!((preview.paper.1 - y - h + 18.0).abs() < 1e-9);
        assert!((w / h - 2.0).abs() < 1e-9);
        if !fit {
            assert!((w - 300.0 * scale / 100.0).abs() < 1e-9);
        } else {
            assert!((w - (preview.paper.0 - 36.0)).abs() < 1e-9);
        }
        let result = s.execute("file.print", p).unwrap();
        assert_eq!(result["sent"], false);
        assert_eq!(result["imageRect"], json!([x, y, w, h]));
        let pdf = std::fs::read(path).unwrap();
        let content = pdf_content(&pdf);
        assert!(content.contains(&format!("q {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /Im0 Do Q")));
        assert_eq!(content.contains(&format!("q -1 0 0 1 {:.2} 0 cm", preview.paper.0)), mirrored);
        let after = s.active().unwrap();
        assert_eq!(after.revision, revision);
        assert_eq!(after.doc.size, before.size);
        assert_eq!(after.doc.resolution_dpi, before.resolution_dpi);
        assert_eq!(photocraft_compose::thumbnail(&before, 32).pixels, photocraft_compose::thumbnail(&after.doc, 32).pixels);
    }
}

/// Checks inclusive signed inch limits, malformed manual offsets and overflow-prone scale
/// or paper inputs at the shared layout boundary, without invoking a printer.
#[test]
fn print_position_and_geometry_bounds_reject_malformed_inputs() {
    let s = session("rgb", 8);
    let doc = &s.active().unwrap().doc;
    for key in ["top", "left"] {
        for value in [json!(-10000.0), json!(10000.0), json!(-0.125)] {
            let mut p = json!({"center": false});
            p[key] = value;
            assert!(layout(doc, &p, "file.print").is_ok());
        }
        for value in [json!(1e308), json!(-10001.0), json!("NaN"), Value::Null] {
            let mut p = json!({"center": false});
            p[key] = value;
            assert!(layout(doc, &p, "file.print").is_err());
        }
    }
    assert!(layout(doc, &json!({"scale": 1e308}), "file.print").is_err());
    assert!(layout(doc, &json!({"paper": [1e308, 792]}), "file.print").is_err());
}

fn tmp(name: &str) -> String {
    let d = std::env::temp_dir().join(format!("photocraft-print-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    // Spelt the way command results spell paths, so an expectation built with `/` matches on
    // Windows too. Win32 takes `/` as a separator, so the directory is still usable as one.
    d.to_string_lossy().replace('\\', "/")
}

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 150, "mode": mode, "depth": depth, "name": "Print Me.psd", "background": "#3366cc"})).unwrap();
    s
}

fn find(h: &[u8], n: &[u8], from: usize) -> usize {
    from + h[from..].windows(n.len()).position(|w| w == n).unwrap()
}

/// The (inflated) image stream of a print PDF: (width, height, colour space, samples).
fn pdf_image(pdf: &[u8]) -> (u32, u32, String, Vec<u8>) {
    let i = find(pdf, b"/Subtype /Image", 0);
    let end = find(pdf, b">>\nstream\n", i);
    let dict = String::from_utf8_lossy(&pdf[i..end]).into_owned();
    let num = |k: &str| dict.split(k).nth(1).unwrap().split_whitespace().next().unwrap().parse::<u32>().unwrap();
    let cs = dict.split("/ColorSpace ").nth(1).unwrap().split(" /BitsPerComponent").next().unwrap().to_string();
    let len = num("/Length ") as usize;
    let start = end + 10;
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&pdf[start..start + len]), &mut out).unwrap();
    (num("/Width "), num("/Height "), cs, out)
}

#[test]
fn print_dry_run_renders_a_pdf_and_reports_the_platform_backend() {
    let dir = tmp("print");
    for depth in [8, 16, 32] {
        let mut s = session("rgb", depth);
        let out = format!("{dir}/rgb-{depth}.pdf");
        let r = s
            .execute(
                "file.print",
                json!({"output": out, "send": true, "dryRun": true, "printer": "Office", "copies": 2, "paper": "a4", "cornerCropMarks": true, "registrationMarks": true, "labels": true}),
            )
            .unwrap();
        let cmd: Vec<String> = serde_json::from_value(r["command"].clone()).unwrap();
        #[cfg(unix)]
        {
            assert_eq!(&cmd[..5], &["lp", "-d", "Office", "-n", "2"]);
            assert!(cmd.contains(&"fit-to-page=false".into()));
            assert!(!cmd.contains(&out), "PDF bytes are streamed instead of passing a path");
        }
        #[cfg(windows)]
        assert_eq!(cmd.first().map(String::as_str), Some("xps-print"));
        assert_eq!(r["sent"], false);
        assert_eq!(r["pdf"], out);
        let pdf = std::fs::read(&out).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595.28 841.89]"));
        let (w, h, cs, data) = pdf_image(&pdf);
        assert_eq!((w, h), (300, 150));
        assert_eq!(cs, "/DeviceRGB");
        assert_eq!(&data[..3], &[0x33, 0x66, 0xcc]);
        // 300 px at 72 ppi = 300 pt, centred.
        let rect: Vec<f64> = serde_json::from_value(r["imageRect"].clone()).unwrap();
        assert!((rect[2] - 300.0).abs() < 1e-6 && (rect[0] - (595.28 - 300.0) / 2.0).abs() < 1e-6);
    }
    // Print to PDF: no spooling by default.
    let mut s = session("gray", 8);
    let out = format!("{dir}/out.pdf");
    let r = s.execute("file.print", json!({"output": out, "scaleToFit": true, "orientation": "landscape"})).unwrap();
    assert_eq!(r["sent"], false);
    assert!(r["command"].is_null());
    let (_, _, cs, _) = pdf_image(&std::fs::read(&out).unwrap());
    assert_eq!(cs, "/DeviceGray");
    let scale = r["scale"].as_f64().unwrap();
    assert!(scale > 200.0, "fit to a landscape letter page: {scale}");
    assert!(s.execute("file.print", json!({"paper": "napkin", "dryRun": true})).is_err());
    assert!(s.execute("file.print", json!({"colorHandling": "photocraftManages", "dryRun": true})).is_err(), "needs a printer profile");
}

/// The Japanese papers are in the table at their metric sizes, their customary names resolve (case,
/// spaces and punctuation ignored), and the sizes that were there before are unchanged.
#[test]
fn japanese_paper_sizes_and_aliases() {
    // mm -> pt, within 0.1 pt.
    for (name, w_mm, h_mm) in [
        ("postcard", 100.0, 148.0),
        ("double-postcard", 148.0, 200.0),
        ("b5", 182.0, 257.0),
        ("b4", 257.0, 364.0),
        ("a6", 105.0, 148.0),
        ("l", 89.0, 127.0),
        ("2l", 127.0, 178.0),
        ("kg", 102.0, 152.0),
        ("6cut", 203.0, 254.0),
        ("4cut", 254.0, 305.0),
    ] {
        let (w, h) = paper_size(name).unwrap_or_else(|| panic!("{name}"));
        let want = (w_mm * 72.0 / 25.4, h_mm * 72.0 / 25.4);
        assert!((w - want.0).abs() < 0.1 && (h - want.1).abs() < 0.1, "{name}: {w} x {h}, wanted {want:?}");
    }
    // The customary and English names resolve to the same paper.
    for (a, b) in [
        ("はがき", "postcard"),
        ("ハガキ", "postcard"),
        ("葉書", "postcard"),
        ("往復はがき", "double-postcard"),
        ("JIS B5", "b5"),
        ("B5 (JIS)", "b5"),
        ("JIS B4", "b4"),
        ("L判", "l"),
        ("Lサイズ", "l"),
        ("l-size", "l"),
        ("2L判", "2l"),
        ("KG判", "kg"),
        ("六切", "6cut"),
        ("6切", "6cut"),
        ("四切", "4cut"),
        ("4切", "4cut"),
        ("A4", "a 4"),
        ("4 × 6", "4x6"),
        ("B5（JIS）", "b5"),
        ("JIS B5.", "b5"),
        ("JIS B5。", "b5"),
    ] {
        assert_eq!(paper_size(a), paper_size(b), "{a} vs {b}");
    }
    assert!(paper_size("napkin").is_none());
    // The papers that were already there keep their sizes.
    assert_eq!(paper_size("letter"), Some((612.0, 792.0)));
    assert_eq!(paper_size("a4"), Some((595.28, 841.89)));
    assert_eq!(paper_size("4x6"), Some((288.0, 432.0)));
    assert_eq!(paper_size("5x7"), Some((360.0, 504.0)));
}

/// A print on はがき or L判 writes a PDF page of that paper's size: 100 × 148 mm is
/// 283.46 × 419.53 pt and 89 × 127 mm is 252.28 × 360.00 pt. The customary names and the JIS
/// spelling work too, and an unknown paper is still refused.
#[test]
fn japanese_paper_sizes_reach_the_pdf_page() {
    let dir = tmp("jp-paper");
    for (paper, w, h) in [("postcard", 283.46, 419.53), ("l", 252.28, 360.00), ("はがき", 283.46, 419.53), ("JIS B5", 515.91, 728.50)] {
        let mut s = session("rgb", 8);
        let out = format!("{dir}/{}.pdf", paper.replace(' ', "_"));
        let r = s.execute("file.print", json!({"output": out, "paper": paper, "scaleToFit": true})).unwrap();
        assert_eq!(r["pdf"], out);
        let pdf = std::fs::read(&out).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        let want = format!("/MediaBox [0 0 {w:.2} {h:.2}]");
        assert!(text.contains(&want), "{paper}: wanted {want}");
    }
    assert!(session("rgb", 8).execute("file.print", json!({"paper": "napkin", "dryRun": true})).is_err());
}

#[test]
fn photocraft_manages_colors_converts_to_the_printer_profile() {
    let mut s = session("rgb", 8);
    let out = format!("{}/managed.pdf", tmp("managed"));
    let r = s
        .execute(
            "file.print",
            json!({"output": out, "dryRun": true, "colorHandling": "photocraftManages", "printerProfile": "coated-cmyk", "intent": "perceptual", "bpc": false}),
        )
        .unwrap();
    assert_eq!(r["color"]["intent"], "perceptual");
    let pdf = std::fs::read(&out).unwrap();
    let (_, _, cs, data) = pdf_image(&pdf);
    assert_eq!(cs, "[/ICCBased 7 0 R]");
    assert!(String::from_utf8_lossy(&pdf).contains("/N 4 /Alternate /DeviceCMYK"));
    assert_eq!(data.len(), 300 * 150 * 4);
    // Blue: lots of cyan, little yellow.
    assert!(data[0] > 150 && data[2] < 60, "{:?}", &data[..4]);
    // The document itself is untouched.
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Rgb);
}

/// The inflated page content stream (object 4).
fn pdf_content(pdf: &[u8]) -> String {
    let i = find(pdf, b"4 0 obj\n", 0);
    let len_at = find(pdf, b"/Length ", i) + 8;
    let len: usize = String::from_utf8_lossy(&pdf[len_at..len_at + 12]).split_whitespace().next().unwrap().parse().unwrap();
    let start = find(pdf, b"stream\n", i) + 7;
    let mut out = String::new();
    std::io::Read::read_to_string(&mut flate2::read::ZlibDecoder::new(&pdf[start..start + len]), &mut out).unwrap();
    out
}

#[test]
fn emulsion_down_mirrors_the_whole_page() {
    let mut s = session("rgb", 8);
    let dir = tmp("emulsion");
    let plain_path = format!("{dir}/plain.pdf");
    let mirrored_path = format!("{dir}/mirrored.pdf");
    let again_path = format!("{dir}/again.pdf");
    let plain = s
        .execute("file.print", json!({"output": plain_path, "dryRun": true, "paper": "a4", "center": false, "left": 1.0, "top": 1.0, "labels": true}))
        .unwrap();
    let mirrored = s
        .execute(
            "file.print",
            json!({"output": mirrored_path, "dryRun": true, "paper": "a4", "center": false, "left": 1.0, "top": 1.0, "labels": true, "emulsionDown": true}),
        )
        .unwrap();
    assert_eq!(plain["emulsionDown"], false);
    assert_eq!(mirrored["emulsionDown"], true);
    // Same layout; only the page is flipped.
    assert_eq!(plain["imageRect"], mirrored["imageRect"]);
    let (p, m) = (std::fs::read(plain["pdf"].as_str().unwrap()).unwrap(), std::fs::read(mirrored["pdf"].as_str().unwrap()).unwrap());
    let (pc, mc) = (pdf_content(&p), pdf_content(&m));
    assert!(!pc.contains("-1 0 0 1"));
    // The flip wraps the image and the label, after the white paper, and is closed again.
    let flip = mc.find("q -1 0 0 1 595.28 0 cm").expect("mirror transform");
    assert!(flip > mc.find("re f Q").unwrap() && flip < mc.find("/Im0 Do").unwrap() && flip < mc.find("Tj").unwrap());
    assert_eq!(mc.matches("q ").count() + mc.matches("q\n").count(), mc.matches("Q\n").count(), "balanced q/Q: {mc}");
    // The pixels themselves are not touched (the transform mirrors them).
    assert_eq!(pdf_image(&p).3, pdf_image(&m).3);
    // Print One Copy keeps it.
    let again = s.execute("file.printOneCopy", json!({"output": again_path, "dryRun": true})).unwrap();
    assert_eq!(again["emulsionDown"], true);
    for r in [plain, mirrored, again] {
        let _ = std::fs::remove_file(r["pdf"].as_str().unwrap());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn page_of(channels: usize, data: Vec<u8>, emulsion_down: bool) -> PrintPage {
    PrintPage {
        paper: (600.0, 800.0),
        image: PrintImage { width: 2, height: 1, channels, data, icc: None },
        rect: (100.0, 200.0, 144.0, 72.0),
        marks: Marks::default(),
        description: None,
        label: None,
        emulsion_down,
        style: PageStyle::default(),
    }
}

#[test]
fn windows_print_image_is_rgb_mirrored_for_emulsion_down() {
    assert_eq!(page_rgb(&page_of(3, vec![1, 2, 3, 4, 5, 6], false)).unwrap(), [1, 2, 3, 4, 5, 6]);
    assert_eq!(page_rgb(&page_of(3, vec![1, 2, 3, 4, 5, 6], true)).unwrap(), [4, 5, 6, 1, 2, 3]);
    assert_eq!(page_rgb(&page_of(1, vec![7, 9], true)).unwrap(), [9, 9, 9, 7, 7, 7]);
    assert!(page_rgb(&page_of(4, vec![0; 8], false)).is_err(), "CMYK can't go to a GDI printer");
    assert!(page_rgb(&page_of(3, vec![0; 5], false)).is_err(), "short data");
    // GDI's origin is the sheet's top-left; Emulsion Down moves the box to the mirrored side.
    assert_eq!(page_rect_top_left(&page_of(3, vec![0; 6], false)), (100.0, 528.0, 144.0, 72.0));
    assert_eq!(page_rect_top_left(&page_of(3, vec![0; 6], true)), (356.0, 528.0, 144.0, 72.0));
}

#[test]
fn native_rgb_route_preserves_pdf_only_color_and_page_content() {
    let mut page = page_of(3, vec![0; 6], false);
    assert!(native_rgb_compatible(&page, "printerManages"));
    page.label = Some("Print Me".into());
    assert!(!native_rgb_compatible(&page, "printerManages"));
    page.label = None;
    page.description = Some("Proof description".into());
    assert!(!native_rgb_compatible(&page, "printerManages"));
    page.description = Some(String::new());
    assert!(native_rgb_compatible(&page, "printerManages"));
    page.image.icc = Some(vec![1, 2, 3]);
    assert!(!native_rgb_compatible(&page, "printerManages"), "preserve embedded source ICC in the PDF route");
    assert!(native_rgb_compatible(&page, "photocraftManages"));
    assert!(native_rgb_compatible(&page, "photoshopManages"));
    assert!(!native_rgb_compatible(&page_of(4, vec![0; 8], false), "photocraftManages"));
    assert!(native_rgb_compatible(&page_of(1, vec![0; 2], false), "noColorManagement"));
}

/// Two printers, the second the default, in place of the system spooler's.
fn test_printers() -> PrinterSource {
    std::sync::Arc::new(|| {
        vec![
            craft_print::Printer { name: "Studio".into(), default: false, two_sided: None, description: String::new() },
            craft_print::Printer { name: "Office".into(), default: true, two_sided: Some(true), description: String::new() },
        ]
    })
}

#[test]
fn printer_commands_answer_without_a_document_and_reject_bad_settings() {
    let mut s = crate::session();
    *s.printer_source_mut() = Some(test_printers());
    let r = s.execute("file.print.printers", json!({})).unwrap();
    assert_eq!(r["supported"], cfg!(windows));
    let listed = if cfg!(windows) { json!([{"name": "Studio", "default": false}, {"name": "Office", "default": true}]) } else { json!([]) };
    assert_eq!(r["printers"], listed);
    assert!(s.execute("file.print.page", json!({"printer": "Anything", "printerSettings": "zz"})).is_err());
    let mut s = session("rgb", 8);
    assert!(s.execute("file.print", json!({"printer": "Anything", "printerSettings": "0102", "send": true})).is_err());
}

/// The GDI route lists a stand-in's printers only on Windows. Elsewhere it answers `Unsupported`
/// as the real route does, so the Print dialog shows the system's printers and paper controls.
#[test]
fn stand_in_printers_reach_the_gdi_route_on_windows_only() {
    let source = test_printers();
    assert_eq!(stand_in_rgb_printers(&source, false), Err(craft_print::rgb::PrintError::Unsupported));
    let listed = stand_in_rgb_printers(&source, true).unwrap();
    assert_eq!(listed.iter().map(|p| (p.name.as_str(), p.default)).collect::<Vec<_>>(), [("Studio", false), ("Office", true)]);
}

/// `file.printers` lists a stand-in's printers everywhere but the browser. In the browser it lists
/// none, as the real command does there.
#[test]
fn stand_in_printers_reach_file_printers_outside_the_browser_only() {
    let source = test_printers();
    assert!(stand_in_printers(Some(&source), true).is_none());
    let listed = stand_in_printers(Some(&source), false).map(|source| source());
    assert_eq!(listed.unwrap_or_default().iter().map(|p| (p.name.as_str(), p.default)).collect::<Vec<_>>(), [("Studio", false), ("Office", true)]);
    assert!(stand_in_printers(None, false).is_none());
}

/// Synthetic driver settings: a DEVMODEW of `size` bytes plus `extra` private driver bytes, every
/// byte a pattern so a stray write shows, with `dmFields` saying only the paper size is set.
fn devmode(size: u16, extra: u16) -> Vec<u8> {
    let mut b: Vec<u8> = (0..usize::from(size) + usize::from(extra)).map(|i| (i % 251) as u8).collect();
    b[68..70].copy_from_slice(&size.to_le_bytes());
    b[70..72].copy_from_slice(&extra.to_le_bytes());
    b[72..76].copy_from_slice(&0x2u32.to_le_bytes()); // DM_PAPERSIZE
    b
}

/// Photoshop's Layout buttons: driver settings turned to landscape or portrait set `dmOrientation`
/// and its `dmFields` bit, and keep every other byte, the driver's private settings included.
#[test]
fn turned_settings_set_the_orientation_and_keep_the_rest() {
    for (size, extra) in [(220u16, 0u16), (220, 48)] {
        let before = devmode(size, extra);
        let dm = craft_print::rgb::DevMode::from_bytes(before.clone()).unwrap();
        for (landscape, orient) in [(true, 2i16), (false, 1i16)] {
            let after = turned_settings(&dm, landscape).unwrap().as_bytes().to_vec();
            assert_eq!(after.len(), before.len());
            assert_eq!(i16::from_le_bytes([after[76], after[77]]), orient, "{size}+{extra} landscape={landscape}");
            assert_eq!(u32::from_le_bytes([after[72], after[73], after[74], after[75]]), 0x3, "DM_ORIENTATION added, DM_PAPERSIZE kept");
            for (i, (a, b)) in after.iter().zip(&before).enumerate() {
                if !(72..76).contains(&i) && !(76..78).contains(&i) {
                    assert_eq!(a, b, "byte {i} changed");
                }
            }
        }
    }
}

/// The driver's paper is turned only when it is the layout's paper the other way round (within
/// the 2 pt a driver's paper may differ by): not for the same paper, another paper or a square one.
#[test]
fn only_the_same_paper_the_other_way_round_is_turned() {
    let (a3, a3_wide) = ((842.29, 1191.14), (1190.55, 841.89));
    assert!(turned_paper(a3, a3_wide), "portrait driver, landscape layout");
    assert!(turned_paper((1191.14, 842.29), (841.89, 1190.55)), "landscape driver, portrait layout");
    assert!(!turned_paper(a3, (841.89, 1190.55)), "same orientation");
    assert!(!turned_paper((595.32, 841.92), a3_wide), "an A4 driver for an A3 layout");
    assert!(!turned_paper((612.0, 612.0), (612.0, 612.0)), "square");
}

/// Driver settings with the paper set as a driver writes it: `dmPaperSize` (`code`) and, when
/// `tenths` is given, `dmPaperWidth` and `dmPaperLength` in tenths of a millimetre, each flagged.
fn paper_devmode(code: i16, tenths: Option<(i16, i16)>) -> craft_print::rgb::DevMode {
    let mut b = devmode(220, 16);
    let mut fields = 0x2u32;
    b[78..80].copy_from_slice(&code.to_le_bytes());
    if let Some((width, length)) = tenths {
        fields |= 0x4 | 0x8;
        b[80..82].copy_from_slice(&length.to_le_bytes());
        b[82..84].copy_from_slice(&width.to_le_bytes());
    }
    b[72..76].copy_from_slice(&fields.to_le_bytes());
    craft_print::rgb::DevMode::from_bytes(b).unwrap()
}

/// #23929: the paper the driver settings print on, read from the public DEVMODE fields: the exact
/// width and length when set, else a standard `DMPAPER_` code; nothing for a driver's own code
/// alone or a size that is no paper.
#[test]
fn settings_paper_reads_the_driver_paper() {
    let near = |got: Option<(f64, f64)>, want: (f64, f64)| got.is_some_and(|g| (g.0 - want.0).abs() < 0.01 && (g.1 - want.1).abs() < 0.01);
    let ten_by_fifteen = settings_paper(&paper_devmode(300, Some((1000, 1500))));
    assert!(near(ten_by_fifteen, (283.46, 425.20)), "10 x 15 cm, got {ten_by_fifteen:?}");
    assert!(near(settings_paper(&paper_devmode(9, Some((1000, 1500)))), (283.46, 425.20)), "width and length override the code");
    assert!(near(settings_paper(&paper_devmode(9, None)), (595.28, 841.89)), "DMPAPER_A4");
    assert!(near(settings_paper(&paper_devmode(1, None)), (612.0, 792.0)), "DMPAPER_LETTER");
    assert_eq!(settings_paper(&paper_devmode(300, None)), None, "a driver's own form by its code alone");
    assert_eq!(settings_paper(&paper_devmode(0, Some((0, 1500)))), None, "a zero width");
    assert_eq!(settings_paper(&paper_devmode(0, Some((-1000, -1500)))), None, "a negative size");
    assert!(near(settings_paper(&paper_devmode(9, Some((10, 10)))), (595.28, 841.89)), "a size too small for a paper falls back to the code");
    // Flags off: the fields hold whatever the driver left there.
    let mut b = paper_devmode(9, Some((1000, 1500))).as_bytes().to_vec();
    b[72..76].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(settings_paper(&craft_print::rgb::DevMode::from_bytes(b).unwrap()), None, "no paper field flagged");
    assert!(!settings_landscape(&paper_devmode(9, None)), "no orientation flagged");
    assert!(settings_landscape(&turned_settings(&paper_devmode(9, None), true).unwrap()));
    assert!(!settings_landscape(&turned_settings(&paper_devmode(9, None), false).unwrap()));
}

/// #23929: a layout on the driver's exact 10 x 15 cm paper passes the 2 pt check `print_windows`
/// makes; the nearest named paper (4x6, 4.5-6.8 pt off) and the A4 the dialog kept do not.
#[test]
fn a_layout_on_the_driver_paper_matches_it() {
    let driver = settings_paper(&paper_devmode(300, Some((1000, 1500)))).unwrap();
    let layout = |paper: Value| super::paper(&json!({"paper": paper}), "file.print").unwrap();
    assert!(driver_paper_matches(driver, layout(json!([driver.0, driver.1]))));
    assert!(driver_paper_matches(driver, layout(json!([283.46, 425.2]))), "the size rounded as the dialog shows it");
    assert!(!driver_paper_matches(driver, layout(json!("4x6"))));
    assert!(!driver_paper_matches(driver, layout(json!("a4"))));
}

/// `file.print.page` takes an orientation and refuses any other value before asking a printer, so
/// the error is the same with or without one.
#[test]
fn printer_page_refuses_an_unknown_orientation() {
    let mut s = crate::session();
    for bad in [json!("sideways"), json!(2), json!(true)] {
        let e = s.execute("file.print.page", json!({"printer": "Anything", "orientation": bad})).unwrap_err().to_string();
        assert!(e.contains("orientation"), "{bad}: {e}");
    }
}

/// A real driver turns: Windows' "Microsoft Print to PDF" on its default (portrait) settings, for a
/// landscape A4 layout, gets settings turned to landscape and a wide page; a portrait layout keeps
/// the driver's own settings. Needs that printer, so it runs by hand:
/// `cargo test -p photocraft-engine --lib a_portrait_driver -- --ignored`.
#[cfg(windows)]
#[test]
#[ignore]
fn a_portrait_driver_turns_for_a_landscape_layout() {
    let printer = "Microsoft Print to PDF";
    let defaults = craft_print::rgb::default_settings(printer).unwrap();
    let a4 = craft_print::rgb::page(printer, Some(&defaults)).unwrap().paper;
    let (settings, page) = settings_for_layout(printer, None, (a4.1, a4.0)).unwrap();
    assert!(settings.is_some(), "turned settings come back");
    assert!((page.paper.0 - a4.1).abs() <= 2.0 && (page.paper.1 - a4.0).abs() <= 2.0, "wide: {:?}", page.paper);
    let (settings, page) = settings_for_layout(printer, None, a4).unwrap();
    assert!(settings.is_none(), "nothing to turn");
    assert!((page.paper.0 - a4.0).abs() <= 2.0, "{:?}", page.paper);
}

#[test]
fn printer_profile_can_be_an_installed_icc_file() {
    let dir = tmp("icc");
    let icc = format!("{dir}/My Paper.icc");
    let output = format!("{dir}/managed.pdf");
    std::fs::write(&icc, craft_cms::Builtin::CoatedCmyk.profile().to_bytes().as_slice()).unwrap();
    let mut s = session("rgb", 16);
    let r = s
        .execute("file.print", json!({"output": output, "dryRun": true, "colorHandling": "photocraftManages", "printerProfile": icc, "emulsionDown": true}))
        .unwrap();
    assert_eq!(r["color"]["printerProfile"], json!(icc));
    let (_, _, cs, data) = pdf_image(&std::fs::read(r["pdf"].as_str().unwrap()).unwrap());
    assert_eq!(cs, "[/ICCBased 7 0 R]");
    assert_eq!(data.len(), 300 * 150 * 4);
    assert!(s.execute("file.print", json!({"dryRun": true, "colorHandling": "photocraftManages", "printerProfile": format!("{dir}/missing.icc")})).is_err());
    let _ = std::fs::remove_file(r["pdf"].as_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// #7410: the settings of the last print survive a relaunch, as Photoshop's do. They are kept in
/// the preferences (without the output, dry-run and send choices), and a new session with those
/// preferences, before printing anything, repeats them with Print One Copy.
#[test]
fn the_last_print_settings_survive_a_relaunch() {
    let mut s = session("rgb", 8);
    assert!(last_print(&s).is_none());
    s.execute("file.print", json!({"dryRun": true, "copies": 3, "paper": "a5", "scale": 50, "intent": "perceptual"})).unwrap();
    let kept = s.prefs().dialogs.get(REMEMBERED).cloned().expect("kept in the preferences");
    assert_eq!((&kept["paper"], &kept["scale"], &kept["intent"]), (&json!("a5"), &json!(50), &json!("perceptual")));
    assert!(kept.get("dryRun").is_none() && kept.get("output").is_none() && kept.get("send").is_none(), "{kept}");
    // A relaunch: a new session with these preferences, nothing printed in it yet.
    let mut t = session("rgb", 8);
    t.prefs.edit(|p| {
        p.dialogs.insert(REMEMBERED.into(), kept.clone());
    });
    assert_eq!(last_print(&t), Some(kept));
    let r = t.execute("file.printOneCopy", json!({"dryRun": true})).unwrap();
    assert_eq!(r["copies"], 1);
    assert_eq!(r["paper"], json!([419.53, 595.28]));
    assert_eq!(r["scale"], 50.0);
}

/// #7410: a printer remembered from an earlier session that the print server no longer lists is
/// dropped before Print One Copy repeats the settings (with its driver settings), so the default
/// printer takes the job; a listed one (in any case) stays, and an empty list can't tell.
#[test]
fn a_vanished_remembered_printer_falls_back_to_the_default() {
    let settings = || json!({"printer": "Office", "printerSettings": "00ff", "paper": "a5"});
    let mut q = settings();
    drop_vanished_printer(&mut q, &["Studio", "Lab"]);
    assert_eq!(q, json!({"paper": "a5"}), "gone: the default printer takes it");
    for listed in [&["Studio", "office"][..], &[][..]] {
        let mut q = settings();
        drop_vanished_printer(&mut q, listed);
        assert_eq!(q, settings(), "{listed:?}");
    }
    let mut q = json!({"printer": "", "paper": "a5"});
    drop_vanished_printer(&mut q, &["Studio"]);
    assert_eq!(q, json!({"printer": "", "paper": "a5"}), "the default printer stays the default");
}

#[test]
fn print_one_copy_keeps_saved_settings_while_the_spooler_is_busy() {
    // In a child, so no other test's print waits for the lock and adds to the count.
    if !in_child("cmd::print_cmds::tests::print_one_copy_keeps_saved_settings_while_the_spooler_is_busy", &[("PHOTOCRAFT_NO_PRINT", "1")]) {
        return;
    }
    for cached in [false, true] {
        let mut s = session("rgb", 8);
        *s.printer_source_mut() = Some(test_printers());
        s.file_menu.last_print = Some(json!({"printer": "Saved printer", "printerSettings": "0011", "paper": "a5"}));
        if cached {
            s.execute("file.printers", json!({})).unwrap();
        }
        let (release, holder) = hold_spooler();
        let before = spooler_waits();
        let result = s.start("file.printOneCopy", json!({"dryRun": true}));
        let waits = spooler_waits() - before;
        let _ = release.send(());
        holder.join().unwrap();
        assert_eq!(waits, 0, "Print One Copy waited for the spooler lock");
        result.unwrap();
        let remembered = last_print(&s).unwrap();
        assert_eq!(remembered["printer"], "Saved printer");
        assert_eq!(remembered["printerSettings"], "0011");
        assert_eq!(remembered["copies"], 1);
    }
}

/// While another print holds the spooler lock, Print One Copy of settings that name no printer
/// sends without waiting for the lock on any thread.
#[test]
fn print_one_copy_without_a_remembered_printer_does_not_wait_for_the_spooler() {
    if !in_child("cmd::print_cmds::tests::print_one_copy_without_a_remembered_printer_does_not_wait_for_the_spooler", &[]) {
        return;
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    *s.printer_source_mut() = Some(test_printers());
    s.file_menu.last_print = Some(json!({"paper": "a5"}));
    let (release, holder) = hold_spooler();
    let before = SPOOLER_WAITS.lock().unwrap().len();
    let r = match s.start("file.printOneCopy", json!({})) {
        Ok(crate::jobs::Started::Job(id)) => s.wait_job(id),
        other => other.map(|_| Value::Null),
    };
    let waits = SPOOLER_WAITS.lock().unwrap().len() - before;
    let _ = release.send(());
    holder.join().unwrap();
    assert_eq!(waits, 0, "the print waited for the spooler lock");
    r.unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// While another print holds the spooler lock, Print One Copy does not wait to list the printers;
/// the job lists them before it sends, a remembered printer they no longer list gives way to the
/// default, and the settings kept for the next print no longer name it. Its driver settings are
/// dropped too; a printer or driver settings the caller passes are kept.
#[test]
fn print_one_copy_checks_the_printer_in_the_job_while_the_spooler_is_busy() {
    if !in_child("cmd::print_cmds::tests::print_one_copy_checks_the_printer_in_the_job_while_the_spooler_is_busy", &[]) {
        return;
    }
    for (extra, printer, settings) in
        [(json!({}), None, None), (json!({"printer": "Named"}), Some("Named"), None), (json!({"printerSettings": "00ee"}), None, Some("00ee"))]
    {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut s = session("rgb", 8);
        *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
        *s.printer_source_mut() = Some(test_printers());
        s.file_menu.last_print = Some(json!({"printer": "Gone", "printerSettings": "0011", "paper": "a5"}));
        let (release, holder) = hold_spooler();
        let before = spooler_waits();
        let all_before = SPOOLER_WAITS.lock().unwrap().len();
        let started = s.start("file.printOneCopy", extra);
        let waits = spooler_waits() - before;
        let r = match started {
            Ok(crate::jobs::Started::Job(id)) => s.wait_job(id),
            other => other.map(|done| match done {
                crate::jobs::Started::Done(v) => v,
                crate::jobs::Started::Job(_) => Value::Null,
            }),
        };
        let job_waits = SPOOLER_WAITS.lock().unwrap().len() - all_before;
        let _ = release.send(());
        holder.join().unwrap();
        assert_eq!(job_waits, 1, "the print job listed the printers under the spooler lock");
        assert_eq!(waits, 0, "Print One Copy waited for the spooler lock");
        r.unwrap();
        let jobs = seen.lock().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].printer.as_deref(), printer, "the printer the job went to");
        let kept = last_print(&s).unwrap();
        assert_eq!(kept.get("printer").and_then(Value::as_str), printer, "{kept}");
        assert_eq!(kept.get("printerSettings").and_then(Value::as_str), settings, "{kept}");
    }
}

#[test]
fn print_one_copy_with_an_empty_server_checks_the_printer_while_the_spooler_is_busy() {
    if !in_child("cmd::print_cmds::tests::print_one_copy_with_an_empty_server_checks_the_printer_while_the_spooler_is_busy", &[]) {
        return;
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    *s.printer_source_mut() = Some(test_printers());
    s.file_menu.last_print = Some(json!({"printer": "Gone", "printerSettings": "0011", "paper": "a5"}));
    let (release, holder) = hold_spooler();
    let before = spooler_waits();
    let started = s.start("file.printOneCopy", json!({"printServer": ""}));
    let waits = spooler_waits() - before;
    let r = match started {
        Ok(crate::jobs::Started::Job(id)) => s.wait_job(id),
        other => other.map(|_| Value::Null),
    };
    let _ = release.send(());
    holder.join().unwrap();
    assert_eq!(waits, 0, "Print One Copy waited for the spooler lock");
    r.unwrap();
    let jobs = seen.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].printer, None);
    let kept = last_print(&s).unwrap();
    assert!(kept.get("printer").is_none(), "{kept}");
    assert!(kept.get("printerSettings").is_none(), "{kept}");
}

#[test]
fn disabled_print_one_copy_does_not_wait_for_the_spooler() {
    if !in_child("cmd::print_cmds::tests::disabled_print_one_copy_does_not_wait_for_the_spooler", &[("PHOTOCRAFT_NO_PRINT", "1")]) {
        return;
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    *s.printer_source_mut() = Some(test_printers());
    s.file_menu.last_print = Some(json!({"printer": "Gone", "printerSettings": "0011", "paper": "a5"}));
    let (release, holder) = hold_spooler();
    let before = SPOOLER_WAITS.lock().unwrap().len();
    let r = match s.start("file.printOneCopy", json!({})) {
        Ok(crate::jobs::Started::Job(id)) => s.wait_job(id),
        other => other.map(|_| Value::Null),
    };
    let waits = SPOOLER_WAITS.lock().unwrap().len() - before;
    let _ = release.send(());
    holder.join().unwrap();
    assert_eq!(waits, 0, "the print waited for the spooler lock");
    let e = r.unwrap_err().to_string();
    assert!(e.contains("printing is disabled"), "{e}");
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn print_one_copy_repeats_the_last_settings() {
    let mut s = session("rgb", 8);
    let first = s.execute("file.print", json!({"dryRun": true, "copies": 3, "paper": "a5", "scale": 50})).unwrap();
    assert!(first["pdf"].is_null());
    let r = s.execute("file.printOneCopy", json!({"dryRun": true})).unwrap();
    assert_eq!(r["copies"], 1);
    assert_eq!(r["paper"], json!([419.53, 595.28]));
    assert_eq!(r["scale"], 50.0);
    let cmd: Vec<String> = serde_json::from_value(r["command"].clone()).unwrap();
    #[cfg(unix)]
    assert_eq!(&cmd[..3], &["lp", "-n", "1"]);
    #[cfg(windows)]
    assert_eq!(cmd.first().map(String::as_str), Some("xps-print"));
    assert!(r["pdf"].is_null());
}

#[test]
fn package_copies_links_and_relinks() {
    let dir = tmp("package");
    let link = format!("{dir}/art.png");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 20, "height": 20, "background": "#ff0000"})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
    let mut s = session("rgb", 8);
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    let copied = format!("{dir}/pkg/Print Me Folder/Links/art.png");
    assert_eq!(r["links"], json!([copied]));
    assert!(std::path::Path::new(&copied).is_file());
    // Reported paths are `/`-spelt on every platform, not the native separator up to `dir` and
    // `/` after it: a client hands them back to the control channel, which takes only `/`.
    let docp = r["document"].as_str().unwrap();
    for p in [r["folder"].as_str().unwrap(), docp, r["links"][0].as_str().unwrap()] {
        assert!(!p.contains('\\'), "{p}");
    }
    assert!(docp.ends_with("Print Me Folder/Print Me.pcraft"));
    let back = photocraft_io::import("Print Me.pcraft", &std::fs::read(docp).unwrap()).unwrap().document;
    let linked: Vec<String> = back
        .walk()
        .iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Smart(so) => match &so.source {
                SmartSource::Linked { path } => Some(path.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(linked.len(), 1);
    assert!(linked[0].ends_with("Links/art.png"), "{linked:?}");
    // The open document still points at the original.
    let open = &s.active().unwrap().doc;
    assert!(
        open.walk()
            .iter()
            .any(|(_, _, l)| matches!(&l.content, LayerContent::Smart(so) if matches!(&so.source, SmartSource::Linked { path } if *path == link)))
    );
}

/// Links whose names collide get distinct copies, even when a renamed copy's name is already
/// another link's name (`b/2-x.png` copied before the third `x.png` would be renamed to it).
#[test]
fn package_never_overwrites_one_link_copy_with_another() {
    let dir = tmp("package-collide");
    let mut s = session("rgb", 8);
    let mut links = Vec::new();
    for (sub, name, colour) in [("a", "x.png", "#ff0000"), ("b", "2-x.png", "#00ff00"), ("c", "x.png", "#0000ff")] {
        std::fs::create_dir_all(format!("{dir}/{sub}")).unwrap();
        let link = format!("{dir}/{sub}/{name}");
        let mut src = crate::session();
        src.execute("file.new", json!({"width": 4, "height": 4, "background": colour})).unwrap();
        crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
        s.execute("file.placeLinked", json!({"path": link})).unwrap();
        links.push(std::fs::read(&link).unwrap());
    }
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    let copies: Vec<&str> = r["links"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(copies.len(), 3);
    let unique: std::collections::HashSet<&&str> = copies.iter().collect();
    assert_eq!(unique.len(), 3, "{copies:?}");
    for (copy, bytes) in copies.iter().zip(&links) {
        assert_eq!(&std::fs::read(copy).unwrap(), bytes, "{copy}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A second package into the same folder writes nothing without `overwrite`; with it the old
/// package is replaced, so the link copy keeps its plain name (#14075).
#[test]
fn package_again_needs_overwrite_and_replaces_the_old_links() {
    let dir = tmp("package-again");
    let link = format!("{dir}/art.png");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 4, "height": 4, "background": "#ff0000"})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
    let mut s = session("rgb", 8);
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    let first = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    let first = first["links"][0].as_str().unwrap().to_string();
    let kept = std::fs::read(&first).unwrap();
    assert!(s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).is_err());
    assert_eq!(std::fs::read(&first).unwrap(), kept);
    let second = s.execute("file.package", json!({"dir": format!("{dir}/pkg"), "overwrite": true})).unwrap();
    let second = second["links"][0].as_str().unwrap();
    assert_eq!(second, first, "the copy keeps its plain name");
    assert!(second.ends_with("Links/art.png"), "{second}");
    assert_eq!(std::fs::read(second).unwrap(), kept);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A missing link placed twice is reported once.
#[test]
fn package_lists_a_missing_link_once() {
    let dir = tmp("package-missing-once");
    let link = format!("{dir}/gone.png");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
    let mut s = session("rgb", 8);
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    std::fs::remove_file(&link).unwrap();
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    assert_eq!(r["missing"], json!([link]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paths_export_as_illustrator_postscript() {
    let mut s = session("rgb", 8);
    // Enabled without paths too: Document Bounds needs none (#13771).
    assert!(s.is_enabled("file.export.pathsToIllustrator"));
    s.edit("paths", |d, _| {
        let tri = Subpath::polygon(&[(10.0, 10.0), (100.0, 10.0), (50.0, 90.0)]);
        let mut curve = Subpath::polyline(&[(0.0, 0.0), (300.0, 150.0)]);
        curve.knots[0] = Knot::smooth(photocraft_geom::Point::new(0.0, 0.0), photocraft_geom::Point::new(0.0, 0.0), photocraft_geom::Point::new(50.0, 0.0));
        d.paths.push(NamedPath { name: "Shapes".into(), path: Path::new(vec![tri, curve]), psd_raw: None, symmetry: None });
        Ok(())
    })
    .unwrap();
    let r = s.execute("file.export.pathsToIllustrator", json!({})).unwrap();
    // LF line endings for these checks; the file has CR ones (#13779).
    let ai = &r["ai"].as_str().unwrap().replace('\r', "\n");
    assert!(ai.starts_with("%!PS-Adobe-2.0\n"));
    assert!(ai.contains("%%BoundingBox: 0 0 300 150"));
    assert!(ai.contains("1 XR\n10.0000 140.0000 m\n100.0000 140.0000 L\n"), "{ai}");
    assert!(ai.contains("\nn\n*U\n") && ai.contains("\nN\n*U\n"));
    assert!(ai.contains(" C\n"), "curve segment");
    let dir = tmp("ai");
    let r = s.execute("file.export.pathsToIllustrator", json!({"path": format!("{dir}/p.ai"), "paths": "Shapes"})).unwrap();
    assert_eq!(r["paths"], 1);
    assert!(s.execute("file.export.pathsToIllustrator", json!({"paths": "Nope"})).is_err());
}

#[test]
fn print_dry_run_without_output_retains_no_pdf() {
    let mut s = session("rgb", 8);
    let result = s.execute("file.print", json!({"dryRun": true})).unwrap();
    assert!(result["pdf"].is_null());
    assert_eq!(result["sent"], false);
    assert!(result["bytes"].as_u64().unwrap() > 100);
    assert!(result["command"].is_array());
    assert!(s.file_menu.last_print.as_ref().unwrap().get("dryRun").is_none());
}

#[test]
fn print_without_sending_requires_output_unless_dry_run_and_forgets_send_override() {
    let mut s = session("rgb", 8);
    let before = s.file_menu.last_print.clone();
    let err = s.execute("file.print", json!({"send": false})).unwrap_err();
    assert!(err.to_string().contains("needs an output path"), "{err}");
    assert_eq!(s.file_menu.last_print, before);
    let result = s.execute("file.print", json!({"send": false, "dryRun": true})).unwrap();
    assert!(result["pdf"].is_null());
    assert!(result["command"].is_null());
    assert!(s.file_menu.last_print.as_ref().unwrap().get("send").is_none());
    let out = format!("{}/export.pdf", tmp("non-sending-export"));
    let result = s.execute("file.print", json!({"output": out, "send": false})).unwrap();
    assert_eq!(result["sent"], false);
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF-1.4"));
    assert!(s.file_menu.last_print.as_ref().unwrap().get("send").is_none());
    s.execute("file.print", json!({"output": out, "send": true, "dryRun": true})).unwrap();
    assert!(s.file_menu.last_print.as_ref().unwrap().get("send").is_none());
}
/// parallel tests are untouched, and the real spool boundary still consumes the PDF bytes.
#[cfg(unix)]
#[test]
fn spool_transport_streams_pdf_and_propagates_refusal() {
    const CHILD: &str = "PHOTOCRAFT_TEST_PRINT_TRANSPORT";
    if let Ok(dir) = std::env::var(CHILD) {
        let mut s = session("rgb", 8);
        let source = s.active().unwrap().doc.id;
        s.execute("file.scripts.scriptEventsManager", json!({"add": {"event": "print", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
        let crate::jobs::Started::Job(job) = s.start("file.print", json!({"printer": "Office", "copies": 3, "paper": "a4", "scale": 50})).unwrap() else {
            panic!("desktop printing must start on a worker");
        };
        assert!(!s.cancel_job(job), "queue side effects must not be reported as cancelled");
        assert_eq!(s.execute("jobs.cancel", json!({})).unwrap()["cancelled"], 0);
        assert!(s.execute("jobs.cancel", json!({"job": job.0})).unwrap_err().to_string().contains("system print queue"));
        s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
        let viewed = s.active().unwrap().doc.id;
        let journal_before_completion = s.journal.len();
        let out = s.wait_job(job).unwrap();
        assert_eq!(s.journal.len(), journal_before_completion + 1, "print hooks must not become duplicate recorded action steps");
        assert_eq!(s.journal.last().unwrap().0, "file.print");
        assert_eq!(s.active().unwrap().doc.id, viewed, "completion keeps the user's tab");
        assert_eq!(s.active().unwrap().doc.size.width, 40, "print hook must not act on the newly viewed document");
        let printed = &s.documents().iter().find(|st| st.doc.id == source).unwrap().doc;
        assert_eq!((printed.size.width, printed.size.height), (150, 300), "print hook ran on the source document");
        assert_eq!(out["sent"], true);
        assert_eq!((out["spooler"].as_str(), out["backend"].as_str()), (Some("request id is Office-42"), Some("lp")));
        assert!(out["pdf"].is_null(), "spool-only printing leaves no diagnostic PDF");
        let pdf = std::fs::read(format!("{dir}/received.pdf")).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 595.28 841.89]"));
        let args = std::fs::read_to_string(format!("{dir}/args")).unwrap();
        assert!(args.contains("fit-to-page=false"));
        assert!(args.contains("-n\n3\n"));
        assert!(!args.contains(".pdf"));
        let remembered = s.file_menu.last_print.clone();
        let explicit = format!("{dir}/saved.pdf");
        let err = s.execute("file.print", json!({"printer": "Refuse", "output": explicit, "send": true})).unwrap_err();
        assert!(err.to_string().contains("queue refused"), "{err}");
        assert!(std::fs::read(&explicit).unwrap().starts_with(b"%PDF-1.4"), "explicit export survives a spool refusal");
        assert_eq!(s.file_menu.last_print, remembered, "failed printing does not replace repeat settings");
        // Export-only choices must not disable submission when Print One Copy repeats settings.
        let export = format!("{dir}/export-only.pdf");
        s.execute("file.print", json!({"printer": "Office", "output": export, "send": false})).unwrap();
        let remembered = s.file_menu.last_print.as_ref().unwrap();
        assert!(remembered.get("send").is_none() && remembered.get("output").is_none());
        let repeat = s.execute("file.printOneCopy", json!({})).unwrap();
        assert_eq!(repeat["sent"], true);
        assert_eq!(repeat["copies"], 1);
        assert!(repeat["pdf"].is_null());
        assert!(!std::fs::read_to_string(format!("{dir}/args")).unwrap().contains(".pdf"));
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("lp");
    std::fs::write(
        &script,
        b"#!/bin/sh\nif [ \"$2\" = Refuse ]; then echo 'queue refused' >&2; exit 1; fi\nprintf '%s\\n' \"$@\" > \"$PHOTOCRAFT_TEST_PRINT_TRANSPORT/args\"\n/bin/cat > \"$PHOTOCRAFT_TEST_PRINT_TRANSPORT/received.pdf\"\necho 'request id is Office-42 (0 file(s))'\n",
    ).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    // `lp` takes a job only when CUPS lists a printer (`lp_route`), so the fake CUPS lists its queues.
    let lpstat = dir.path().join("lpstat");
    std::fs::write(
        &lpstat,
        b"#!/bin/sh\nif [ \"$1\" = -e ]; then printf 'Office\\nRefuse\\n'; else printf 'printer Office is idle.\\nprinter Refuse is idle.\\n'; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&lpstat, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "cmd::print_cmds::tests::spool_transport_streams_pdf_and_propagates_refusal", "--nocapture"])
        .env(CHILD, dir.path())
        .env("PATH", dir.path())
        // The child spools into the fake `lp` above, so a shell that blocks real printing
        // (`PHOTOCRAFT_NO_PRINT`, see `disabled_printing_never_spools`) must not stop it.
        .env_remove("PHOTOCRAFT_NO_PRINT")
        .output()
        .unwrap();
    assert!(result.status.success(), "{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"), "child must select the transport test");
}

#[test]
fn disabled_printing_never_spools() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    super::disable_printing();
    assert!(super::printing_disabled());
    let e = s.execute("file.print", json!({})).unwrap_err().to_string();
    assert!(e.contains("printing is disabled"), "{e}");
    assert!(s.execute("file.printOneCopy", json!({})).is_err());
    // Nor does it ask a driver for its page: on a Windows runner that call can hang, holding SPOOLER.
    let e = s.execute("file.print.page", json!({})).unwrap_err().to_string();
    assert!(e.contains("printing is disabled"), "{e}");
    // Bad values are still the error they were, before the check.
    let e = s.execute("file.print.page", json!({"orientation": "sideways"})).unwrap_err().to_string();
    assert!(e.contains("orientation"), "{e}");
    // With printing on the command goes past the switch to the printer route: off Windows the GDI route has no
    // printers, so a named printer's page is the route's own refusal (no driver is asked there).
    #[cfg(not(windows))]
    {
        let e = super::page_of_printer(&json!({"printer": "Anything"}), false).unwrap_err().to_string();
        assert!(!e.contains("printing is disabled"), "{e}");
    }
    // A dry run still renders and reports the command it would have run.
    let r = s.execute("file.print", json!({"dryRun": true})).unwrap();
    assert_eq!(r["sent"], false);
    assert!(r["command"].is_array(), "{r}");
}

#[test]
fn printers_lists_the_spooler_destinations_without_a_document() {
    let mut s = crate::session();
    *s.printer_source_mut() = Some(test_printers());
    for params in [json!({}), json!({"printServer": null}), json!({"printServer": ""})] {
        let r = s.execute("file.printers", params).unwrap();
        assert_eq!(r["printers"], json!([{"name": "Studio", "default": false}, {"name": "Office", "default": true}]));
        assert_eq!(r["default"], "Office");
    }
    *s.printer_source_mut() = Some(std::sync::Arc::new(Vec::new));
    let r = s.execute("file.printers", json!({})).unwrap();
    assert_eq!((r["printers"].clone(), r["default"].clone()), (json!([]), Value::Null));
}

#[test]
fn printer_list_schema_accepts_named_servers() {
    crate::install().unwrap();
    let spec = crate::commands::find("file.printers").unwrap();
    let params = crate::param_schema::of(spec).unwrap();
    let server = params.param("printServer").unwrap();
    for address in ["office:631", "/run/cups/cups.sock"] {
        assert!(server.accepts(&json!(address)), "{address}");
    }
}

#[test]
fn printer_list_rejects_a_misspelled_server_before_querying_the_spooler() {
    let mut s = crate::session();
    *s.printer_source_mut() = Some(std::sync::Arc::new(|| panic!("invalid parameters must not query the local spooler")));
    let err = s.execute("file.printers", json!({"printSever": "office"})).unwrap_err().to_string();
    assert!(err.contains("unknown parameter `printSever`") && err.contains("printServer"), "{err}");
}

#[test]
fn printer_list_rejects_non_string_servers_before_querying_the_spooler() {
    let mut s = crate::session();
    *s.printer_source_mut() = Some(std::sync::Arc::new(|| panic!("invalid parameters must not query the local spooler")));
    for server in [json!(42), json!(false), json!(["office"]), json!({"host": "office"})] {
        let err = s.execute("file.printers", json!({"printServer": server})).unwrap_err().to_string();
        assert!(err.contains("`printServer` must be a string"), "{err}");
    }
}

/// Threads that list printers at the same time enter the spooler one at a time: the stand-in
/// printer list records how many threads were inside it at once.
#[test]
fn printer_listings_enter_the_spooler_one_thread_at_a_time() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    const THREADS: usize = 8;
    let inside = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let start = Arc::new(Barrier::new(THREADS));
    let threads: Vec<_> = (0..THREADS)
        .map(|i| {
            let (inside, most, start) = (Arc::clone(&inside), Arc::clone(&most), Arc::clone(&start));
            std::thread::spawn(move || {
                let mut s = crate::session();
                *s.printer_source_mut() = Some(Arc::new(move || {
                    let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    inside.fetch_sub(1, Ordering::SeqCst);
                    vec![craft_print::Printer { name: "Office".into(), default: true, two_sided: None, description: String::new() }]
                }));
                start.wait();
                for _ in 0..3 {
                    // `file.print.printers` lists the stand-in on Windows only.
                    let id = if i % 2 == 0 || !cfg!(windows) { "file.printers" } else { "file.print.printers" };
                    assert_eq!(s.execute(id, json!({})).unwrap()["printers"][0]["name"], "Office");
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(most.load(Ordering::SeqCst), 1, "two threads were in the printer listing at once");
}

/// A caller that panics inside the spooler leaves it usable for later callers.
#[test]
fn a_panic_inside_the_spooler_does_not_block_later_callers() {
    let panicked = std::thread::spawn(|| with_spooler::<()>(|| panic!("a driver call panicked"))).join();
    assert!(panicked.is_err());
    assert_eq!(with_spooler(|| 7), 7);
    let mut s = crate::session();
    *s.printer_source_mut() = Some(test_printers());
    assert_eq!(s.execute("file.printers", json!({})).unwrap()["default"], "Office");
}

/// A driver call made while this thread already holds the spooler (a command run from the Print
/// dialog's `try_with_spooler`) runs at once.
#[test]
fn a_thread_holding_the_spooler_does_not_wait_for_itself() {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = crate::session();
        *s.printer_source_mut() = Some(test_printers());
        // Inside one outer hold, so no other test takes the lock between the calls.
        let answers = with_spooler(|| {
            let nested = with_spooler(|| with_spooler(|| 7));
            let tried = try_with_spooler(|| with_spooler(|| try_with_spooler(|| 8)));
            let listed = try_with_spooler(|| s.execute("file.printers", json!({})).unwrap()["default"].clone());
            (nested, tried, listed)
        });
        done.send(answers).unwrap();
    });
    // Bounded, so a thread that waits for itself fails the test rather than hanging it.
    let answers = finished.recv_timeout(std::time::Duration::from_secs(30)).expect("a thread holding the spooler waited for itself");
    assert_eq!(answers, (7, Some(Some(8)), Some(json!("Office"))));
}

/// While another thread is in the spooler (a print job being handed over, Print Settings…), the
/// Print dialog's listings return at once with the last lists this process got.
#[test]
fn listings_without_waiting_return_the_last_lists_while_the_spooler_is_busy() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let mut s = crate::session();
    *s.printer_source_mut() = Some(Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        vec![craft_print::Printer { name: "Office".into(), default: true, two_sided: None, description: String::new() }]
    }));
    let (held_tx, held) = mpsc::channel();
    let (release, released_rx) = mpsc::channel::<()>();
    let released = Arc::new(AtomicBool::new(false));
    let holder = {
        let released = Arc::clone(&released);
        let mut lister = crate::session();
        *lister.printer_source_mut() = s.printer_source().cloned();
        std::thread::spawn(move || {
            with_spooler(|| {
                // Lists this stand-in's printers once with the lock held, so another test's listing
                // cannot replace the last lists before the listings below.
                held_tx.send((list_system_printers(&lister), list_rgb_printers(&lister))).unwrap();
                // Bounded, so a listing that waits fails the test rather than hanging it.
                let _ = released_rx.recv_timeout(std::time::Duration::from_secs(5));
                released.store(true, Ordering::SeqCst);
            });
        })
    };
    let (kept, kept_rgb) = held.recv().unwrap();
    let before = asked.load(Ordering::SeqCst);
    let listed = printers_without_waiting(&mut s);
    let listed_rgb = rgb_printers_without_waiting(&s);
    assert!(!released.load(Ordering::SeqCst), "the listing waited for the spooler");
    release.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), before, "a printer list was asked for while the spooler was busy");
    assert_eq!(listed, printers_answer(kept));
    assert_eq!(listed_rgb, kept_rgb);
}

#[test]
fn listings_without_waiting_skip_the_lists_of_another_stand_in() {
    uncached_listings_do_not_wait(true);
}

#[test]
fn listings_without_waiting_return_empty_when_no_list_was_cached() {
    uncached_listings_do_not_wait(false);
}

fn uncached_listings_do_not_wait(cache_other: bool) {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let mut s = crate::session();
    *s.printer_source_mut() = Some(Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        vec![craft_print::Printer { name: "Proofing".into(), default: true, two_sided: None, description: String::new() }]
    }));
    let (held_tx, held) = mpsc::channel();
    let (release, released_rx) = mpsc::channel();
    let released = Arc::new(AtomicBool::new(false));
    let done = Arc::clone(&released);
    let holder = std::thread::spawn(move || {
        with_spooler(|| {
            if cache_other {
                let mut other = crate::session();
                *other.printer_source_mut() = Some(test_printers());
                list_system_printers(&other);
                let _ = list_rgb_printers(&other);
            } else {
                *LAST_PRINTERS.lock().unwrap() = None;
                *LAST_RGB_PRINTERS.lock().unwrap() = None;
            }
            held_tx.send(()).unwrap();
            let _ = released_rx.recv_timeout(std::time::Duration::from_secs(5));
            done.store(true, Ordering::SeqCst);
        });
    });
    held.recv().unwrap();
    let listed = printers_without_waiting(&mut s);
    let listed_rgb = rgb_printers_without_waiting(&s);
    let waited = released.load(Ordering::SeqCst);
    let _ = release.send(());
    holder.join().unwrap();
    assert!(!waited, "an uncached listing waited for the spooler");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert_eq!(listed, printers_answer(Vec::new()));
    assert_eq!(listed_rgb, Err(craft_print::rgb::PrintError::Unsupported));
    with_spooler(|| {
        let listed = printers_without_waiting(&mut s);
        let listed_rgb = rgb_printers_without_waiting(&s);
        assert_eq!(listed["printers"], json!([{"name": "Proofing", "default": true}]));
        let names = listed_rgb.map(|list| list.into_iter().map(|p| p.name).collect::<Vec<_>>());
        if cfg!(windows) {
            assert_eq!(names, Ok(vec!["Proofing".to_string()]));
        } else {
            assert_eq!(names, Err(craft_print::rgb::PrintError::Unsupported));
        }
    });
}

/// Spooling tests run in a child process: `disable_printing` is process-wide and a test above
/// sets it, and CI sets `PHOTOCRAFT_NO_PRINT` for the whole shell. True in the child, which runs
/// the test body; the parent starts the child and checks that it passed.
fn in_child(test: &str, envs: &[(&str, &str)]) -> bool {
    const CHILD: &str = "PHOTOCRAFT_TEST_PRINT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test, "--nocapture"]).env(CHILD, "1").env_remove("PHOTOCRAFT_NO_PRINT");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    // Bounded: a child stuck in a printer dialog or a driver must not hang the suite.
    let mut child = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let out = child.wait_with_output().unwrap();
    assert!(
        status.is_some_and(|s| s.success()),
        "{}\nstdout: {}\nstderr: {}",
        if status.is_none() { "the child did not finish within 120 s and was killed" } else { "the child failed" },
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    false
}

/// A spooler that keeps every job it gets.
fn recording_spooler(preferred: bool, seen: &std::sync::Arc<std::sync::Mutex<Vec<PrintJob>>>) -> Spooler {
    let seen = std::sync::Arc::clone(seen);
    Spooler {
        name: "test",
        preferred,
        run: std::sync::Arc::new(move |job: &PrintJob| {
            seen.lock().unwrap().push(job.clone());
            Ok("queued".into())
        }),
    }
}

/// A custom event on Print (#26531) fires with the built-in one, on the printed document.
#[test]
fn a_custom_print_event_runs_on_the_printed_document_after_a_tab_switch() {
    if !in_child("cmd::print_cmds::tests::a_custom_print_event_runs_on_the_printed_document_after_a_tab_switch", &[]) {
        return;
    }
    const EVENTS: &str = "file.scripts.scriptEventsManager";
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    let printed = s.active().unwrap().doc.id;
    let before = s.active().unwrap().doc.size;
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    s.execute(EVENTS, json!({"addEvent": {"name": "Print Name", "label": "file.print"}})).unwrap();
    s.execute(EVENTS, json!({"add": {"event": "file.print", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    let crate::jobs::Started::Job(job) = s.start("file.print", json!({})).unwrap() else {
        panic!("a print that is sent runs as a job");
    };
    // The user moves to another document while the print runs.
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    s.wait_job(job).unwrap();
    let viewed = s.active().unwrap().doc.size;
    assert_eq!((viewed.width, viewed.height), (40, 10), "the viewed document is left alone: {:?}", s.file_menu.event_log);
    let source = s.documents().iter().find(|st| st.doc.id == printed).unwrap().doc.size;
    assert_eq!((source.width, source.height), (before.height, before.width), "the binding rotated the printed document");
    assert_eq!(s.file_menu.event_log.len(), 1, "{:?}", s.file_menu.event_log);
}

/// A print whose document was closed while it ran has no document for its events: none fire on another one.
#[test]
fn a_custom_print_event_does_not_run_on_another_document_when_the_printed_one_closed() {
    if !in_child("cmd::print_cmds::tests::a_custom_print_event_does_not_run_on_another_document_when_the_printed_one_closed", &[]) {
        return;
    }
    const EVENTS: &str = "file.scripts.scriptEventsManager";
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    let printed = s.active().unwrap().doc.id;
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    s.execute(EVENTS, json!({"addEvent": {"name": "Print Name", "label": "file.print"}})).unwrap();
    s.execute(EVENTS, json!({"add": {"event": "file.print", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    let crate::jobs::Started::Job(job) = s.start("file.print", json!({})).unwrap() else {
        panic!("a print that is sent runs as a job");
    };
    // The user opens another document and closes the printed one while the print runs.
    s.execute("file.new", json!({"width": 40, "height": 10})).unwrap();
    let index = s.documents().iter().position(|st| st.doc.id == printed).unwrap();
    s.set_active(index);
    s.execute("file.close", json!({"force": true})).unwrap();
    s.wait_job(job).unwrap();
    let left = s.active().unwrap().doc.size;
    assert_eq!((left.width, left.height), (40, 10), "the document left open is not rotated: {:?}", s.file_menu.event_log);
    // The next command's custom event still fires.
    s.execute(EVENTS, json!({"addEvent": {"name": "Flip Name", "label": "image.imageRotation.flipCanvasHorizontal"}})).unwrap();
    s.execute(EVENTS, json!({"add": {"event": "image.imageRotation.flipCanvasHorizontal", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    s.execute("image.imageRotation.flipCanvasHorizontal", json!({})).unwrap();
    let left = s.active().unwrap().doc.size;
    assert_eq!((left.width, left.height), (10, 40), "the next command fires its event: {:?}", s.file_menu.event_log);
}

/// A print does not lock its document: one closed and opened again under its id while the print runs is another
/// opening, and gets no event of the print.
#[test]
fn a_custom_print_event_does_not_run_on_a_reopened_document_with_the_printed_ones_id() {
    if !in_child("cmd::print_cmds::tests::a_custom_print_event_does_not_run_on_a_reopened_document_with_the_printed_ones_id", &[]) {
        return;
    }
    const EVENTS: &str = "file.scripts.scriptEventsManager";
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    let printed = s.active().unwrap().doc.id;
    let before = s.active().unwrap().doc.size;
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    s.execute(EVENTS, json!({"addEvent": {"name": "Print Name", "label": "file.print"}})).unwrap();
    s.execute(EVENTS, json!({"add": {"event": "file.print", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    s.execute(EVENTS, json!({"add": {"event": "print", "steps": [["image.imageRotation.90cw", {}]]}})).unwrap();
    let crate::jobs::Started::Job(job) = s.start("file.print", json!({})).unwrap() else {
        panic!("a print that is sent runs as a job");
    };
    // The printed document is closed and a copy opens under its id while the print runs.
    let index = s.documents().iter().position(|st| st.doc.id == printed).unwrap();
    let serial = s.document_serial(printed);
    let copy = (*s.close(index).unwrap().doc).clone();
    let opened = s.add_document(copy, None);
    assert_eq!(s.documents()[opened].doc.id, printed, "the fixture: the copy has the closed document's ID");
    assert_ne!(s.document_serial(printed), serial, "the fixture: it is another opening");
    s.wait_job(job).unwrap();
    let left = s.documents()[opened].doc.size;
    assert_eq!((left.width, left.height), (before.width, before.height), "the reopened document is not rotated: {:?}", s.file_menu.event_log);
    assert!(s.file_menu.event_log.is_empty(), "{:?}", s.file_menu.event_log);
}

#[test]
fn a_preferred_app_spooler_takes_the_job() {
    if !in_child("cmd::print_cmds::tests::a_preferred_app_spooler_takes_the_job", &[]) {
        return;
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut s = session("rgb", 8);
    *s.print_spooler_mut() = Some(recording_spooler(true, &seen));
    let r = s.execute("file.print", json!({"copies": 2, "paper": "a4", "orientation": "landscape"})).unwrap();
    assert_eq!((r["sent"].as_bool(), r["backend"].as_str(), r["spooler"].as_str()), (Some(true), Some("test"), Some("queued")));
    assert!(r["pdf"].is_null(), "{r}");
    let jobs = seen.lock().unwrap();
    let job = &jobs[0];
    assert!(job.pdf.starts_with(b"%PDF-1.4"));
    assert_eq!((job.copies, job.title.as_str(), job.printer.as_deref(), job.landscape), (2, "Print Me.psd", None, true));
    assert!((job.paper.0 - 841.89).abs() < 0.01 && (job.paper.1 - 595.28).abs() < 0.01);
    drop(jobs);
    // A named print server asks for the IPP route, preferred spooler or not.
    let e = s.execute("file.print", json!({"printServer": "127.0.0.1:1"})).unwrap_err().to_string();
    assert!(e.contains("no print server at 127.0.0.1:1") || e.contains("not available on Windows"), "{e}");
    assert_eq!(seen.lock().unwrap().len(), 1);
    // "output" keeps the file and does not spool unless asked.
    let out = format!("{}/out.pdf", tmp("output"));
    let r = s.execute("file.print", json!({"output": out})).unwrap();
    assert_eq!((r["sent"].as_bool(), r["pdf"].as_str()), (Some(false), Some(out.as_str())));
    assert!(std::path::Path::new(&out).exists());
}

#[cfg(unix)]
#[test]
fn a_printer_listing_past_its_deadline_is_killed_and_reaped() {
    let soon = || std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut echo = std::process::Command::new("sh");
    echo.args(["-c", "echo printer Office is idle."]);
    assert_eq!(output_by(echo, soon()), Some((true, "printer Office is idle.\n".to_string())));
    let mut failed = std::process::Command::new("sh");
    failed.args(["-c", "exit 1"]);
    assert_eq!(output_by(failed, soon()), Some((false, String::new())), "a failed listing is told apart from an empty one");
    let mut flood = std::process::Command::new("sh");
    flood.args(["-c", "head -c 2000000 /dev/zero"]);
    assert_eq!(output_by(flood, soon()), None, "an oversized listing is no answer");
    // A hung lpstat: given up at the deadline, and killed, so nothing is left waiting on it.
    // The shell records its pid (renamed into place, so it is never read half written) before it
    // hangs. On a loaded runner it may not even start before a short deadline kills it (run
    // 46908834939), so the deadline grows until the shell got that far.
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let mut pid = None;
    for wait_ms in [300, 2_000, 10_000] {
        let wait = std::time::Duration::from_millis(wait_ms);
        let mut hung = std::process::Command::new("sh");
        hung.arg("-c").arg(format!("echo $$ > '{0}.part' && mv '{0}.part' '{0}'; exec sleep 30", pid_file.display()));
        let started = std::time::Instant::now();
        assert_eq!(output_by(hung, started + wait), None);
        assert!(started.elapsed() < wait + std::time::Duration::from_secs(5), "the deadline must cut the 30 s wait short");
        pid = std::fs::read_to_string(&pid_file).ok();
        if pid.is_some() {
            break;
        }
    }
    let pid = pid.expect("the hung shell started within 10 s");
    // `kill -0` fails for a process that no longer exists, on every Unix.
    let alive = std::process::Command::new("kill").args(["-0", pid.trim()]).stderr(std::process::Stdio::null()).status().unwrap().success();
    assert!(!alive, "the hung process must be killed and reaped");
    assert_eq!(output_by(std::process::Command::new("/nonexistent/lpstat"), soon()), None);
}

#[test]
fn lp_takes_the_job_only_when_cups_lists_a_printer_and_picks_the_only_one() {
    let p = |name: &str, default: bool| craft_print::Printer { name: name.into(), default, two_sided: None, description: String::new() };
    let job = craft_print::Job::default();
    // No printers: no lp route, so the portal still gets the job.
    assert!(lp_route(&job, &[]).is_none());
    assert_eq!(lp_route(&job, &[p("Office", false)]).and_then(|j| j.printer), Some("Office".into()));
    assert_eq!(lp_route(&job, &[p("Office", false), p("Lab", true)]).and_then(|j| j.printer), None, "lp picks the default itself");
    assert_eq!(lp_route(&job, &[p("Office", false), p("Lab", false)]).and_then(|j| j.printer), None);
    let asked = craft_print::Job { printer: Some("Lab".into()), ..Default::default() };
    assert_eq!(lp_route(&asked, &[p("Office", false)]).and_then(|j| j.printer), Some("Lab".into()));
    // A named printer goes to lp even when CUPS lists none: listing can be forbidden while
    // printing is not, and the portal can't honour a name.
    assert_eq!(lp_route(&asked, &[]).and_then(|j| j.printer), Some("Lab".into()));
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
mod cups {
    use super::ipp_fixture::{
        Attribute, OP_CUPS_GET_CLASSES, OP_CUPS_GET_DEFAULT, OP_CUPS_GET_PRINTERS, OP_PRINT_JOB, Request, TAG_JOB_GROUP, TAG_NAME, TAG_PRINTER_GROUP,
    };
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::mpsc;

    fn printer(name: &str, is_default: bool) -> craft_print::cups::Queue {
        craft_print::cups::Queue { name: name.into(), info: String::new(), state: 3, accepting_jobs: true, is_default, is_class: false }
    }

    #[test]
    fn the_printer_is_the_requested_one_else_the_default_else_the_only_one() {
        let two = [printer("Office", false), printer("Lab", true)];
        assert_eq!(resolve_printer(None, Some("Lab"), &two).ok(), Some("Lab".into()));
        assert_eq!(resolve_printer(Some("office"), Some("Lab"), &two).ok(), Some("Office".into()));
        assert_eq!(resolve_printer(None, None, &two[..1]).ok(), Some("Office".into()));
        match resolve_printer(None, None, &two) {
            Err(SpoolError::Failed(e)) => assert!(e.contains("no default printer") && e.contains("Office, Lab"), "{e}"),
            _ => panic!("several printers and no default must fail"),
        }
        match resolve_printer(Some("Nope"), Some("Lab"), &two) {
            Err(SpoolError::Failed(e)) => assert!(e.contains("`Nope`") && e.contains("Office, Lab"), "{e}"),
            _ => panic!("an unknown printer must fail"),
        }
        match resolve_printer(None, None, &[]) {
            Err(SpoolError::NoRoute(e)) => assert!(e.contains("no printer is set up"), "{e}"),
            _ => panic!("no printers is no route"),
        }
        // A printer asked for by name on a server without any is a failure, not a missing route.
        match resolve_printer(Some("Office"), None, &[]) {
            Err(SpoolError::Failed(e)) => assert!(e.contains("`Office`") && e.contains("none"), "{e}"),
            _ => panic!("a named printer never falls through"),
        }
        // A missing configured default must never redirect the document to another printer.
        assert!(matches!(resolve_printer(None, Some("Gone"), &two[..1]), Err(SpoolError::Failed(_))));
        // With no printer listed there is nothing to redirect to, so the app's fallback route stays open.
        assert!(matches!(resolve_printer(None, Some("Gone"), &[]), Err(SpoolError::NoRoute(_))));
    }

    /// What the fake received per request: op, attributes, document.
    type Seen = (u16, Vec<Attribute>, Vec<u8>);

    /// A fake CUPS on a TCP port: lists `printers` and `classes`, names `default`, accepts jobs
    /// as id 42. Answers for as long as the test process lives.
    fn fake_cups(printers: &'static [&'static str], classes: &'static [&'static str], default: Option<&'static str>) -> (String, mpsc::Receiver<Seen>) {
        fake_cups_with_failure(printers, classes, default, None)
    }

    fn fake_cups_with_failure(
        printers: &'static [&'static str],
        classes: &'static [&'static str],
        default: Option<&'static str>,
        failed_op: Option<u16>,
    ) -> (String, mpsc::Receiver<Seen>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let mut reader = BufReader::new(stream);
                let (mut first, mut line, mut len) = (String::new(), String::new(), 0usize);
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if first.is_empty() {
                        first = line.clone();
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                if first.is_empty() {
                    continue; // a reachability probe
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                let (op, attrs, doc) = super::ipp_fixture::parse_request(&body).unwrap();
                let request_id = u32::from_be_bytes(body[4..8].try_into().unwrap());
                let list = |names: &[&str]| {
                    if names.is_empty() {
                        return Request::new(0x0406, request_id).end();
                    }
                    let mut r = Request::new(0, request_id);
                    for p in names {
                        r.group(TAG_PRINTER_GROUP);
                        r.attr(TAG_NAME, "printer-name", p.as_bytes());
                    }
                    r.end()
                };
                let reply = match op {
                    op if Some(op) == failed_op => Request::new(0x0500, request_id).end(),
                    OP_CUPS_GET_PRINTERS => list(printers),
                    OP_CUPS_GET_CLASSES => list(classes),
                    OP_CUPS_GET_DEFAULT => match default {
                        Some(d) => {
                            let mut r = Request::new(0, request_id);
                            r.group(TAG_PRINTER_GROUP);
                            r.attr(TAG_NAME, "printer-name", d.as_bytes());
                            r.end()
                        }
                        None => Request::new(0x0406, request_id).end(),
                    },
                    OP_PRINT_JOB => {
                        let mut r = Request::new(0, request_id);
                        r.group(TAG_JOB_GROUP);
                        r.integer("job-id", 42);
                        r.end()
                    }
                    _ => Request::new(0x0501, request_id).end(),
                };
                let _ = tx.send((op, attrs, doc));
                let mut out = reader.into_inner();
                let _ = out.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n", reply.len()).as_bytes());
                let _ = out.write_all(&reply);
                let _ = out.flush();
            }
        });
        (server, rx)
    }

    #[test]
    fn uncertain_default_never_submits_to_the_only_visible_printer() {
        for failed_op in [Some(OP_CUPS_GET_CLASSES), Some(OP_CUPS_GET_DEFAULT), None] {
            let (server, rx) = fake_cups_with_failure(&["Office"], &[], Some("PrivateClass"), failed_op);
            let mut job = PrintJob {
                pdf: b"%PDF-1.4\n".to_vec(),
                printer: None,
                copies: 1,
                title: "Routing test".into(),
                server: Some(server),
                paper: (612., 792.),
                landscape: false,
            };
            assert!(cups_spool(&job).is_err(), "uncertain or unavailable default must not redirect: {failed_op:?}");
            assert!(!rx.try_iter().any(|(op, _, _)| op == OP_PRINT_JOB), "no document may be sent");
            job.printer = Some("Office".into());
            assert_eq!(cups_spool(&job).ok().as_deref(), Some("job 42 on Office"));
            assert!(rx.try_iter().any(|(op, _, _)| op == OP_PRINT_JOB), "explicit known printer remains usable");
        }
    }

    /// The shared client refuses a reply whose IPP version or request id differs from its request,
    /// so a job is only accepted when the fake echoes both.
    #[test]
    fn fake_reply_preserves_shared_ipp_version_and_request_id() {
        let (server, rx) = fake_cups(&["Office"], &[], None);
        let job = PrintJob {
            pdf: b"%PDF-1.4\n".to_vec(),
            printer: Some("Office".into()),
            copies: 1,
            title: "Echo test".into(),
            server: Some(server),
            paper: (612., 792.),
            landscape: false,
        };
        assert_eq!(cups_spool(&job).ok().as_deref(), Some("job 42 on Office"));
        assert!(rx.try_iter().any(|(op, _, _)| op == OP_PRINT_JOB));
    }

    #[test]
    fn a_named_server_is_printed_to_over_ipp() {
        if !in_child("cmd::print_cmds::tests::cups::a_named_server_is_printed_to_over_ipp", &[]) {
            return;
        }
        let (server, rx) = fake_cups(&["Office"], &["Lab"], Some("Lab"));
        let mut s = session("rgb", 8);
        let r = s.execute("file.print", json!({"printServer": server, "copies": 3})).unwrap();
        assert_eq!((r["sent"].as_bool(), r["backend"].as_str(), r["spooler"].as_str()), (Some(true), Some("ipp"), Some("job 42 on Lab")));
        assert!(r["pdf"].is_null());
        let job = std::iter::from_fn(|| rx.try_recv().ok()).find(|(op, _, _)| *op == OP_PRINT_JOB).expect("a Print-Job request");
        let attr = |name: &str| job.1.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("{name}"));
        assert!(attr("printer-uri").text().ends_with("/classes/Lab"), "{}", attr("printer-uri").text());
        assert_eq!(
            (attr("copies").int(), attr("job-name").text().as_str(), attr("document-format").text().as_str()),
            (Some(3), "Print Me.psd", "application/pdf")
        );
        assert!(job.2.starts_with(b"%PDF-1.4"));
        // The requested printer, in any case; an unknown one names the choices.
        let r = s.execute("file.print", json!({"printServer": server, "printer": "office"})).unwrap();
        assert_eq!(r["spooler"], "job 42 on Office");
        let job = std::iter::from_fn(|| rx.try_recv().ok()).filter(|(op, _, _)| *op == OP_PRINT_JOB).last().expect("the second Print-Job");
        assert!(job.1.iter().any(|a| a.name == "printer-uri" && a.text().ends_with("/printers/Office")));
        let e = s.execute("file.print", json!({"printServer": server, "printer": "Nope"})).unwrap_err().to_string();
        assert!(e.contains("`Nope`") && e.contains("Office, Lab"), "{e}");
        // Printers can be listed.
        let r = s.execute("file.printers", json!({"printServer": server})).unwrap();
        let names: Vec<&str> = r["printers"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!((names, r["default"].as_str()), (vec!["Office", "Lab"], Some("Lab")));
        assert_eq!(
            (r["printers"][1]["default"].as_bool(), r["printers"][1]["class"].as_bool(), r["printers"][0]["class"].as_bool()),
            (Some(true), Some(true), Some(false))
        );
    }

    /// A printer remembered on a named server that no longer lists it gives way to the server's
    /// default even while another print holds the local spooler lock.
    #[test]
    fn print_one_copy_checks_a_named_server_while_the_spooler_is_busy() {
        if !in_child("cmd::print_cmds::tests::cups::print_one_copy_checks_a_named_server_while_the_spooler_is_busy", &[]) {
            return;
        }
        let (server, _rx) = fake_cups(&["Office"], &[], Some("Office"));
        let mut s = session("rgb", 8);
        s.file_menu.last_print = Some(json!({"printServer": server, "printer": "Gone"}));
        let (release, holder) = super::hold_spooler();
        let before = super::spooler_waits();
        let r = s.execute("file.printOneCopy", json!({}));
        let waits = super::spooler_waits() - before;
        let _ = release.send(());
        holder.join().unwrap();
        assert_eq!(waits, 0, "Print One Copy waited for the spooler lock");
        let r = r.unwrap();
        assert_eq!((r["backend"].as_str(), r["spooler"].as_str()), (Some("ipp"), Some("job 42 on Office")));
    }

    #[test]
    fn without_a_printer_the_app_spooler_takes_over() {
        if !in_child("cmd::print_cmds::tests::cups::without_a_printer_the_app_spooler_takes_over", &[]) {
            return;
        }
        let (server, _rx) = fake_cups(&[], &[], None);
        let mut s = session("gray", 8);
        let e = s.execute("file.print", json!({"printServer": server})).unwrap_err().to_string();
        assert!(e.contains("no printer is set up"), "{e}");
        // Asking for a printer by name never falls through to another route.
        let e = s.execute("file.print", json!({"printServer": server, "printer": "Office"})).unwrap_err().to_string();
        assert!(e.contains("`Office`"), "{e}");
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        *s.print_spooler_mut() = Some(recording_spooler(false, &seen));
        let r = s.execute("file.print", json!({"printServer": server})).unwrap();
        assert_eq!((r["backend"].as_str(), r["spooler"].as_str()), (Some("test"), Some("queued")));
        assert_eq!(seen.lock().unwrap().len(), 1);
        // An unreachable named server is a failure, not a missing route.
        let e = s.execute("file.print", json!({"printServer": "127.0.0.1:1"})).unwrap_err().to_string();
        assert!(e.contains("no print server at"), "{e}");
        let r = s.execute("file.printers", json!({"printServer": "127.0.0.1:1"})).unwrap();
        assert!(r["printers"].as_array().unwrap().is_empty() && r["note"].as_str().unwrap().contains("no print server"));
    }

    /// The Flatpak case: no `lp` on the path, so the job goes to the system's CUPS over IPP
    /// (`CUPS_SERVER` names it here), and with no print server at all to the app's spooler.
    /// Runs in a child process, since the path is process-wide.
    #[test]
    fn without_lp_the_job_goes_over_ipp_then_to_the_app_spooler() {
        const CHILD: &str = "PHOTOCRAFT_TEST_PRINT_NO_LP";
        if std::env::var_os(CHILD).is_some() {
            let mut s = session("rgb", 8);
            let r = s.execute("file.print", json!({"copies": 2})).unwrap();
            assert_eq!((r["sent"].as_bool(), r["backend"].as_str(), r["spooler"].as_str()), (Some(true), Some("ipp"), Some("job 42 on Office")));
            let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            *s.print_spooler_mut() = Some(recording_spooler(false, &seen));
            // The IPP route first, then the app's spooler only when there is no server.
            let r = s.execute("file.print", json!({})).unwrap();
            assert_eq!(r["backend"], "ipp");
            assert!(seen.lock().unwrap().is_empty());
            // (CUPS_SERVER is read per job; an unreachable one is no route.)
            let r = s.execute("file.print", json!({"printServer": "127.0.0.1:1"})).unwrap_err().to_string();
            assert!(r.contains("no print server at"), "{r}");
            println!("child ok");
            return;
        }
        let (server, rx) = fake_cups(&["Office"], &[], Some("Office"));
        let no_lp = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cmd::print_cmds::tests::cups::without_lp_the_job_goes_over_ipp_then_to_the_app_spooler", "--nocapture"])
            .env(CHILD, "1")
            .env("PATH", no_lp.path())
            .env("CUPS_SERVER", &server)
            .env_remove("PHOTOCRAFT_NO_PRINT")
            .output()
            .unwrap();
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success() && stdout.contains("child ok"), "stdout: {stdout}\nstderr: {stderr}");
        let jobs = std::iter::from_fn(|| rx.try_recv().ok()).filter(|(op, _, _)| *op == OP_PRINT_JOB).count();
        assert_eq!(jobs, 2, "both prints reached the fake CUPS");
    }
}

/// #5884, #8272: a Windows image without a loadable Windows.Data.Pdf.dll or prntvpt.dll reports
/// an error instead of aborting at the delay-load stub. The checks run against a fixture
/// `System32`, so they don't depend on what the host has installed.
#[cfg(target_os = "windows")]
#[test]
fn windows_print_components_are_detected_by_loading_their_dlls() {
    let system_dll_loads = |name| dll_loads(&system_dll(&system_root(), name));
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("System32")).unwrap();
    for name in [WINDOWS_PDF_DLL, PRINT_TICKET_DLL] {
        let dll = system_dll(dir.path(), name);
        assert!(!dll_loads(&dll), "{name}: missing");
        // Present but not loadable counts as missing.
        std::fs::write(&dll, b"MZ").unwrap();
        assert!(!dll_loads(&dll), "{name}: not loadable");
    }
    // Both stubs fail to load, so both checks report the missing component.
    assert!(require_print_tickets_at(dir.path()).is_err());
    assert!(require_windows_pdf_at(dir.path()).is_err());
    // With a loadable prntvpt.dll (the host's, copied in) only the PDF check still fails: it
    // checks Windows.Data.Pdf.dll itself, not just the Print Ticket API.
    let tickets = system_dll(dir.path(), PRINT_TICKET_DLL);
    if system_dll_loads(PRINT_TICKET_DLL) && std::fs::copy(system_dll(&system_root(), PRINT_TICKET_DLL), &tickets).is_ok() {
        assert_eq!(require_print_tickets_at(dir.path()).is_ok(), dll_loads(&tickets));
        assert!(require_windows_pdf_at(dir.path()).is_err(), "Windows.Data.Pdf.dll is still a stub");
    }
    // The wrappers follow the loader on the real Windows directory (a stripped image may lack either).
    let host_tickets = system_dll_loads(PRINT_TICKET_DLL);
    assert_eq!(require_print_tickets().is_ok(), host_tickets);
    assert_eq!(require_windows_pdf().is_ok(), system_dll_loads(WINDOWS_PDF_DLL) && host_tickets);
}

/// Off Windows there are no Windows print components to check, so both checks pass.
#[cfg(not(target_os = "windows"))]
#[test]
fn the_windows_pdf_check_is_a_no_op_elsewhere() {
    assert!(require_windows_pdf().is_ok());
    assert!(require_print_tickets().is_ok());
}

/// A 500 × 1000 pt document (72 ppi) on A3 (841.89 × 1190.55 pt): its height sets the fit.
fn a3_layout(extra: Value) -> Result<PrintLayout> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 1000, "resolution": 72})).unwrap();
    let mut p = json!({"paper": "a3", "scaleToFit": true});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    layout(&s.active().unwrap().doc, &p, "file.print")
}

#[test]
fn scale_to_fit_fills_a_borderless_printable_area() {
    let (pw, ph) = (841.89, 1190.55);
    // Without a printable area, the fixed 18 pt margin stays (CUPS, PDF).
    let l = a3_layout(json!({})).unwrap();
    assert!((l.scale - (ph - 36.0) / 1000.0).abs() < 1e-9, "{l:?}");
    // Borderless: the driver reports the whole sheet (#7782: a Canon PRO-1000 reports its A3 as
    // 842.29 × 1191.14 pt), and the image reaches the paper's edges.
    let l = a3_layout(json!({"printable": [0.0, 0.0, 842.29, 1191.14]})).unwrap();
    assert!((l.scale - ph / 1000.0).abs() < 1e-9, "{l:?}");
    let (x, y, w, h) = l.rect;
    assert!(y.abs() < 1e-9 && (h - ph).abs() < 1e-9 && (x - (pw - w) / 2.0).abs() < 1e-9, "{l:?}");
}

#[test]
fn scale_to_fit_stays_inside_an_uneven_printable_area() {
    let (pw, ph) = (841.89, 1190.55);
    // 17 pt left and right, 14 pt at the top, 48 pt at the bottom (from the top-left, as
    // `file.print.page` reports it). The layout's rect has its origin at the bottom-left.
    let l = a3_layout(json!({"printable": [17.0, 14.0, pw - 34.0, ph - 62.0]})).unwrap();
    assert!((l.scale - (ph - 62.0) / 1000.0).abs() < 1e-9, "{l:?}");
    let (x, y, w, h) = l.rect;
    assert!((y - 48.0).abs() < 1e-9 && (y + h - (ph - 14.0)).abs() < 1e-9, "fills the printable height: {l:?}");
    assert!((x - (pw - w) / 2.0).abs() < 1e-9, "centred between equal side margins: {l:?}");
    // Crop and registration marks keep their 36 pt inset, inside the printable area.
    let l = a3_layout(json!({"printable": [17.0, 14.0, pw - 34.0, ph - 62.0], "cornerCropMarks": true})).unwrap();
    assert!((l.scale - (ph - 62.0 - 72.0) / 1000.0).abs() < 1e-9, "{l:?}");
    assert!((l.rect.1 - 84.0).abs() < 1e-9, "{l:?}");
    // Scale to fit off: the printable area changes nothing.
    let l = a3_layout(json!({"printable": [17.0, 14.0, pw - 34.0, ph - 62.0], "scaleToFit": false})).unwrap();
    assert_eq!(l, a3_layout(json!({"scaleToFit": false})).unwrap());
}

#[test]
fn a_bad_printable_area_is_refused() {
    let portrait = json!([0.0, 0.0, 842.29, 1191.14]);
    for bad in [
        json!([0, 0, 100]),
        json!([0, 0, 0, 100]),
        json!([0, 0, 100, -5]),
        json!("whole"),
        json!([2000, 0, 100, 100]),
        json!([0, "oops", 0, 842.29, 1191.14]),
        json!([0, 0, 842.29, null]),
    ] {
        assert!(a3_layout(json!({ "printable": bad })).is_err(), "{bad}");
    }
    // A portrait sheet's area on a landscape layout is another paper, not a rounding error.
    assert!(a3_layout(json!({"printable": portrait, "orientation": "landscape"})).is_err());
}

#[test]
fn emulsion_down_fits_the_mirrored_printable_area() {
    let (pw, ph) = (841.89, 1190.55);
    // 10 pt on the left, 40 pt on the right of the sheet as the driver sees it. The page is
    // mirrored as it prints, so the image box (before mirroring) must fit the mirror image.
    // A wide image, so the printable width sets the fit.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 500, "resolution": 72})).unwrap();
    let p = json!({"paper": "a3", "scaleToFit": true, "printable": [10.0, 0.0, pw - 50.0, ph], "emulsionDown": true});
    let l = layout(&s.active().unwrap().doc, &p, "file.print").unwrap();
    let (x, _, w, _) = l.rect;
    let printed = (pw - x - w, pw - x);
    assert!(printed.0 >= 10.0 - 1e-9 && printed.1 <= pw - 40.0 + 1e-9, "printed at {printed:?}: {l:?}");
}

/// A native print fits only the driver's area: one the caller passed is dropped when the
/// driver can't give one for this paper (no such paper here, or no driver at all).
#[test]
fn a_native_print_drops_a_printable_area_the_driver_did_not_give() {
    let p = with_driver_printable(&json!({"paper": [500.0, 500.0], "printable": [0.0, 0.0, 100.0, 100.0], "scaleToFit": true}));
    assert!(p.get("printable").is_none(), "{p}");
    assert_eq!(p["paper"], json!([500.0, 500.0]));
}

#[test]
fn a_print_uses_the_printable_area_but_does_not_remember_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 1000, "resolution": 72})).unwrap();
    let r = s.execute("file.print", json!({"paper": "a3", "scaleToFit": true, "printable": [0.0, 0.0, 842.29, 1191.14], "dryRun": true})).unwrap();
    assert!((r["scale"].as_f64().unwrap() - 119.055).abs() < 1e-6, "{r}");
    // The next print (Print One Copy, or the dialog on another printer or to PDF) reads its own.
    let last = last_print(&s).unwrap();
    assert!(last.get("printable").is_none() && last["scaleToFit"] == true, "{last}");
}

#[test]
fn a_rejected_printable_area_fails_the_print_and_changes_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 1000, "resolution": 72})).unwrap();
    s.execute("file.print", json!({"paper": "a3", "scale": 50, "dryRun": true})).unwrap();
    let before = (last_print(&s), s.prefs.get().dialogs.get(REMEMBERED).cloned(), s.active().unwrap().doc.clone());
    for printable in [json!([2000, 0, 100, 100]), json!([0, "oops", 0, 842.29, 1191.14])] {
        let r = s.execute("file.print", json!({"paper": "a3", "scaleToFit": true, "printable": printable, "dryRun": true}));
        assert!(r.is_err(), "{printable}: {r:?}");
    }
    assert!(before == (last_print(&s), s.prefs.get().dialogs.get(REMEMBERED).cloned(), s.active().unwrap().doc.clone()));
    // A print at a manual scale doesn't read the area, so a stale one doesn't fail it.
    let r = s.execute("file.print", json!({"paper": "a3", "scale": 50, "printable": [0.0, 0.0, 842.29, 1191.14], "orientation": "landscape", "dryRun": true}));
    assert!(r.is_ok(), "{r:?}");
    // Marks need room only to fit: a small manual scale in a 60 pt-wide area prints.
    let r = s.execute("file.print", json!({"paper": "a3", "scale": 5, "printable": [0, 0, 60, 1191.14], "cornerCropMarks": true, "dryRun": true}));
    assert!(r.is_ok(), "{r:?}");
    let r = s.execute("file.print", json!({"paper": "a3", "scaleToFit": true, "printable": [0, 0, 60, 1191.14], "cornerCropMarks": true, "dryRun": true}));
    assert!(r.is_err(), "{r:?}");
}

#[test]
fn package_of_a_document_named_after_a_windows_device_is_written() {
    // On Windows a folder named `nul` is the NUL device: the save failed with "path not found".
    let dir = tmp("package-device-name");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "name": "nul.psd"})).unwrap();
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    // The folder is "nul Folder" (#13098), no device name; the document in it still is renamed.
    assert_eq!(r["folder"].as_str().unwrap(), format!("{dir}/pkg/nul Folder"));
    let document = r["document"].as_str().unwrap();
    assert!(document.ends_with("pkg/nul Folder/nul_.pcraft"), "{document}");
    assert!(std::path::Path::new(document).is_file());
}

/// A dry-run print to `name`.pdf with `extra` params; returns the result and the PDF content stream.
fn print_with(s: &mut Session, dir: &str, name: &str, extra: Value) -> (Value, Vec<u8>) {
    let mut p = json!({"output": format!("{dir}/{name}.pdf"), "dryRun": true, "paper": "a4", "center": false, "left": 1.0, "top": 1.0});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    let r = s.execute("file.print", p).unwrap();
    let pdf = std::fs::read(r["pdf"].as_str().unwrap()).unwrap();
    (r, pdf)
}

#[test]
fn zero_bleed_prints_exactly_as_before() {
    let mut s = session("rgb", 8);
    let dir = tmp("bleed-zero");
    let (plain, a) = print_with(&mut s, &dir, "plain", json!({"cornerCropMarks": true}));
    let (zero, b) = print_with(&mut s, &dir, "zero", json!({"cornerCropMarks": true, "bleed": 0.0}));
    assert_eq!(a, b, "bleed 0 must not change a single byte");
    assert_eq!(plain["bleed"], 0.0);
    assert_eq!(zero["bleed"], 0.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bleed_puts_corner_crop_marks_on_the_trim_line_outside_the_image() {
    let mut s = session("rgb", 8);
    let dir = tmp("bleed");
    let (r, pdf) = print_with(&mut s, &dir, "bleed", json!({"cornerCropMarks": true, "centerCropMarks": true, "bleed": 0.125}));
    assert_eq!(r["bleed"], 0.125);
    let rect: Vec<f64> = r["imageRect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    let (x, y, w, h) = (rect[0], rect[1], rect[2], rect[3]);
    let c = pdf_content(&pdf);
    // Bottom-left corner (PDF is bottom-up): the horizontal mark runs left from 6 pt outside the
    // image, 9 pt (0.125 in) above the image's bottom edge; the vertical one 9 pt right of its left edge.
    assert!(c.contains(&format!("{:.2} {:.2} m {:.2} {:.2} l S", x - 6.0, y + 9.0, x - 24.0, y + 9.0)), "{c}");
    assert!(c.contains(&format!("{:.2} {:.2} m {:.2} {:.2} l S", x + 9.0, y - 6.0, x + 9.0, y - 24.0)), "{c}");
    // Top-right corner, mirrored.
    assert!(c.contains(&format!("{:.2} {:.2} m {:.2} {:.2} l S", x + w + 6.0, y + h - 9.0, x + w + 24.0, y + h - 9.0)), "{c}");
    assert!(c.contains(&format!("{:.2} {:.2} m {:.2} {:.2} l S", x + w - 9.0, y + h + 6.0, x + w - 9.0, y + h + 24.0)), "{c}");
    // Centre crop marks are on the midlines, which a symmetric bleed does not move.
    assert!(c.contains(&format!("{:.2} {:.2} m {:.2} {:.2} l S", x + w / 2.0, y - 6.0, x + w / 2.0, y - 24.0)), "{c}");
    // Print One Copy repeats the last print, bleed included.
    let again = s.execute("file.printOneCopy", json!({"output": format!("{dir}/again.pdf"), "dryRun": true})).unwrap();
    assert_eq!(again["bleed"], 0.125);
    // The image box itself is unchanged: bleed moves marks, not pixels.
    let (plain, _) = print_with(&mut s, &dir, "plain", json!({"cornerCropMarks": true}));
    assert_eq!(plain["imageRect"], r["imageRect"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bleed_without_corner_crop_marks_changes_nothing() {
    let mut s = session("rgb", 8);
    let dir = tmp("bleed-nomarks");
    let (_, a) = print_with(&mut s, &dir, "plain", json!({"registrationMarks": true}));
    let (r, b) = print_with(&mut s, &dir, "bleed", json!({"registrationMarks": true, "bleed": 0.1}));
    assert_eq!(a, b);
    assert_eq!(r["bleed"], 0.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_bleed_is_an_error_not_a_panic() {
    let mut s = session("rgb", 8);
    // The test document prints 300 × 150 pt, so 1.05 in (75.6 pt) leaves no trim box.
    for bleed in [json!(-0.1), json!("0.1"), json!(true), json!([0.1]), json!(1.05), json!(1e308)] {
        let r = s.execute("file.print", json!({"dryRun": true, "send": false, "output": "", "cornerCropMarks": true, "bleed": bleed}));
        assert!(matches!(r, Err(EngineError::BadParams { .. })), "bleed {bleed}: {r:?}");
    }
}

#[test]
fn print_strings_keep_winansi_accents_and_punctuation() {
    assert_eq!(pdf_string("Café – résumé"), r"(Caf\351 \226 r\351sum\351)");
    assert_eq!(pdf_string("€ ‘quote’ “double” • Œœ Šš Žž Ÿ"), r"(\200 \221quote\222 \223double\224 \225 \214\234 \212\232 \216\236 \237)");
    assert_eq!(pdf_string("é7"), r"(\3517)", "octal escapes must have three digits before a digit");
}

#[test]
fn print_strings_keep_pdf_delimiters_safe_and_fallback_bounded() {
    assert_eq!(pdf_string(r"a(b)\c"), r"(a\(b\)\\c)");
    assert_eq!(pdf_string("\n\r\t\0\u{7f}\u{81}中😀"), "(????????)");
    assert_eq!(pdf_string(""), "()");
}

#[test]
fn printed_pdf_uses_winansi_for_labels_and_descriptions() {
    let mut page = page_of(3, vec![255; 6], false);
    page.label = Some("Café – résumé.psd".into());
    page.description = Some("Price: €20 (proof)".into());
    let pdf = print_pdf(&page);
    assert!(String::from_utf8_lossy(&pdf).contains("/Encoding /WinAnsiEncoding"));
    let content = pdf_content(&pdf);
    assert!(content.contains(r"(Caf\351 \226 r\351sum\351.psd) Tj"), "{content}");
    assert!(content.contains(r"(Price: \20020 \(proof\)) Tj"), "{content}");
    assert!(content.is_ascii(), "encoded bytes are escaped, never UTF-8 text operands");
}

/// The linked path is document data: a file the session's gate refuses is packaged as missing,
/// never copied into the package (#sec).
#[test]
fn package_skips_links_the_session_refuses() {
    fn deny_png_paths(_: &str, p: &Value) -> Result<()> {
        match p.get("path").and_then(Value::as_str) {
            Some(path) if path.ends_with(".png") => Err(other(format!("source path refused: {path}"))),
            _ => Ok(()),
        }
    }
    let dir = tmp("package_refused");
    let link = format!("{dir}/art.png");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 20, "height": 20, "background": "#ff0000"})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
    let mut s = session("rgb", 8);
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    s.authorize = Some(deny_png_paths);
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    assert_eq!(r["links"], json!([]));
    assert_eq!(r["missing"], json!([link]));
    assert!(!std::path::Path::new(&format!("{dir}/pkg/Print Me Folder/Links/art.png")).exists());
}

/// A gate that allows `file.package` but refuses the command the renderer reads linked files with
/// still keeps the file out of the package.
#[test]
fn package_applies_the_source_read_gate() {
    fn deny_source_reads(id: &str, _: &Value) -> Result<()> {
        if id == "layer.smartObjects.updateModifiedContent" { Err(other("source reads are refused")) } else { Ok(()) }
    }
    let dir = tmp("package_read_gate");
    let link = format!("{dir}/art.png");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 20, "height": 20, "background": "#ff0000"})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
    let mut s = session("rgb", 8);
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    s.authorize = Some(deny_source_reads);
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    assert_eq!(r["missing"], json!([link]));
    s.authorize = None;
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg2")})).unwrap();
    assert_eq!(r["links"].as_array().map(Vec::len), Some(1), "an ungated package still copies the link");
}

/// A gate that approves `file.package` by its `dir` still sees that `dir` when the link is checked:
/// the link's `path` is added to the package params, not put in their place.
#[test]
fn package_source_check_keeps_the_package_params() {
    fn allow_package_with_dir(id: &str, p: &Value) -> Result<()> {
        if id == "file.package" && p.get("dir").is_none() { Err(other("file.package needs an approved dir")) } else { Ok(()) }
    }
    let dir = tmp("package_keeps_params");
    let link = format!("{dir}/art.png");
    let mut src = crate::session();
    src.execute("file.new", json!({"width": 20, "height": 20, "background": "#ff0000"})).unwrap();
    crate::file_cmds::save_doc(&src.active().unwrap().doc, &link, None).unwrap();
    let mut s = session("rgb", 8);
    s.execute("file.placeLinked", json!({"path": link})).unwrap();
    s.authorize = Some(allow_package_with_dir);
    let r = s.execute("file.package", json!({"dir": format!("{dir}/pkg")})).unwrap();
    assert_eq!(r["missing"], json!([]));
    assert_eq!(r["links"].as_array().map(Vec::len), Some(1));
}

#[test]
fn postscript_comment_text_cannot_end_its_line() {
    assert_eq!(ps_comment_text("a\nshowpage\r%x"), "a showpage %x");
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
#[test]
fn local_cups_routes_keep_ipv4_fallback_after_localhost() {
    let name = |server: Option<craft_print::cups::Server>| server.map(|s| cups_server_name(&s));
    // Only the IPv4 loopback answers: the route list still reaches it after `localhost`.
    assert_eq!(name(first_local_cups(|s| cups_server_name(s) == "127.0.0.1:631")).as_deref(), Some("127.0.0.1:631"));
    // `localhost` is preferred over the IPv4 address when both answer.
    let both = name(first_local_cups(|s| matches!(cups_server_name(s).as_str(), "localhost:631" | "127.0.0.1:631")));
    assert_eq!(both.as_deref(), Some("localhost:631"));
    assert!(first_local_cups(|_| false).is_none());
}
