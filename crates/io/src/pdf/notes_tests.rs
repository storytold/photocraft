//! #11796: a document's notes are saved into its PDF as text annotations (ISO 32000
//! `/Subtype /Text`, each with a `/Popup`), and [`read_notes`] reads them back with their text,
//! author, colour, open state and date; positions come back in page points, so they scale onto a
//! canvas by canvas height / page height. Hostile or truncated input never panics.

use super::*;
use lopdf::Object;
use photocraft_color::{PixelFormat, SampleType};
use photocraft_doc::{Layer, LayerContent, Note, Size};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

/// A white 600 × 400 RGB document at `dpi` with `notes`.
fn doc_with(notes: Vec<Note>, dpi: f32) -> Document {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut d = Document::new("notes.pdf", Size { width: 600, height: 400 }, ColorMode::Rgb, SampleType::U8);
    let mut s = Surface::new(fmt);
    let px: Vec<f32> = [1.0, 1.0, 1.0, 1.0].iter().copied().cycle().take(600 * 400 * 4).collect();
    s.write_region(Rect::from_xywh(0, 0, 600, 400), &px);
    d.layers = vec![Layer::new("Paper", LayerContent::Raster(s))].into();
    d.resolution_dpi = dpi;
    d.notes = notes;
    d
}

/// Three invented notes: plain, non-Latin text with an author and colour, and one near the corner.
fn three() -> Vec<Note> {
    vec![
        Note {
            text: "first".into(),
            author: "Ana".into(),
            position: [92.0, 90.0],
            popup: [112.0, 90.0, 352.0, 230.0],
            modified: "D:20260102030405Z".into(),
            ..Default::default()
        },
        Note {
            text: "línea 2 ✓\nsecond line".into(),
            author: "Bo Ström".into(),
            color: photocraft_color::Color::rgb(0.2, 0.6, 1.0),
            position: [292.0, 190.0],
            popup: [312.0, 190.0, 552.0, 330.0],
            open: true,
            modified: "D:20251231235959+01'00'".into(),
        },
        Note { text: String::new(), position: [582.0, 370.0], ..Default::default() },
    ]
}

fn pdf_of(d: &Document) -> Vec<u8> {
    export(d, false, &Interrupt::NONE).unwrap().bytes
}

#[test]
fn notes_are_written_as_text_annotations_with_popups() {
    let bytes = pdf_of(&doc_with(three(), 72.0));
    let pdf = lopdf::Document::load_mem(&bytes).expect("another reader opens the saved PDF");
    let (_, page) = pdf.get_pages().into_iter().next().expect("one page");
    let page = pdf.get_dictionary(page).unwrap();
    let annots = page.get(b"Annots").and_then(Object::as_array).expect("the page lists its annotations");
    assert_eq!(annots.len(), 6, "a text annotation and its popup per note");
    let dict = |o: &Object| pdf.get_dictionary(o.as_reference().unwrap()).unwrap();
    let text: Vec<_> = annots.iter().map(dict).filter(|a| a.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Text".as_slice())).collect();
    assert_eq!(text.len(), 3);
    // Note 1 at (92, 90) px on a 400 pt page at 72 ppi: its icon's top-left is (92, 310) in PDF space.
    let rect: Vec<f32> = text[0].get(b"Rect").and_then(Object::as_array).unwrap().iter().map(|v| v.as_float().unwrap()).collect();
    assert_eq!(rect, vec![92.0, 290.0, 112.0, 310.0]);
    let popup = dict(text[1].get(b"Popup").unwrap());
    assert_eq!(popup.get(b"Subtype").and_then(Object::as_name).unwrap(), b"Popup");
    let color: Vec<f32> = text[1].get(b"C").and_then(Object::as_array).unwrap().iter().map(|v| v.as_float().unwrap()).collect();
    assert_eq!(color, vec![0.2, 0.6, 1.0]);
    // A PDF separates paragraphs with CR, not the app's LF.
    let contents = decode_text_string(text[1].get(b"Contents").and_then(Object::as_str).unwrap());
    assert_eq!(contents, "línea 2 ✓\rsecond line");
}

#[test]
fn the_saved_notes_read_back_unchanged() {
    for dpi in [72.0, 300.0] {
        let want = three();
        let bytes = pdf_of(&doc_with(want.clone(), dpi));
        let (got, page_height) = read_notes(&bytes).unwrap();
        let s = f64::from(dpi) / 72.0;
        assert!((page_height * s - 400.0).abs() < 1e-6, "{dpi} ppi: the page is the canvas, {page_height} pt");
        assert_eq!(got.len(), 3, "{dpi} ppi");
        for (g, w) in got.iter().zip(&want) {
            // Back on the 400 px canvas: canvas height / page height.
            for k in 0..2 {
                assert!((g.position[k] * s - w.position[k]).abs() < 1.0, "{dpi} ppi: {:?} vs {:?}", g.position, w.position);
            }
            // The app's line break is LF: the saved CR comes back as LF.
            let want_text = w.text.replace('\r', "\n");
            assert_eq!((g.text.as_str(), g.author.as_str(), g.open, g.modified.as_str()), (want_text.as_str(), w.author.as_str(), w.open, w.modified.as_str()));
            let (gc, wc) = (g.color.to_rgb(), w.color.to_rgb());
            assert!(gc.iter().zip(wc).all(|(a, b)| (a - b).abs() < 1.0 / 512.0), "{gc:?} vs {wc:?}");
        }
        // The popup rectangle comes back too.
        let p = got[1].popup.map(|v| v * s);
        assert!(p.iter().zip([312.0, 190.0, 552.0, 330.0]).all(|(a, b)| (a - b).abs() < 1.0), "{p:?}");
    }
}

#[test]
fn notes_are_saved_with_an_embedded_profile_and_xmp() {
    // A flate-compressed profile (binary bytes) and an XMP packet with multi-byte characters
    // are objects of the shared writer's output; the notes go in beside them.
    let mut d = doc_with(Vec::new(), 72.0);
    let profile: Vec<u8> = (0u32..6000).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    d.icc_profile = Some(std::sync::Arc::new(profile));
    d.metadata.xmp = Some(std::sync::Arc::from(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><dc:title>Tätigkeitsbericht ✓ 日本語</dc:title></x:xmpmeta>\n<?xpacket end=\"w\"?>",
    ));
    let plain = pdf_of(&d);
    assert!(plain.windows(11).any(|w| w == b"[/ICCBased "), "the profile is embedded");
    d.notes = three();
    let bytes = pdf_of(&d);
    lopdf::Document::load_mem(&bytes).expect("another reader opens the saved PDF");
    let (got, _) = read_notes(&bytes).unwrap();
    assert_eq!(got.len(), 3, "the notes are saved next to the profile and metadata");
}

#[test]
fn a_binary_last_object_does_not_hide_the_trailer() {
    // The last 512 bytes of the writer's output can start inside a binary stream (or half way
    // through a multi-byte character): the trailer is found on the raw bytes all the same.
    let plain = pdf_of(&doc_with(Vec::new(), 72.0));
    let xref = plain.windows(5).rposition(|w| w == b"\nxref").unwrap() + 1;
    for junk in [&[0xFF_u8, 0x80, 0xC3][..], "日".as_bytes().get(..2).unwrap()] {
        let mut pdf = plain[..xref].to_vec();
        pdf.extend(junk.iter().copied().cycle().take(700));
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
        pdf.extend_from_slice(&plain[xref..]);
        assert!(std::str::from_utf8(&pdf[pdf.len() - 512..]).is_err(), "the last 512 bytes are not UTF-8");
        let (prev, size, root) = trailer_of(&pdf).expect("the trailer is read");
        assert_eq!(root, "1 0 R");
        assert!(prev > 0 && size > 1);
        assert!(with_notes(pdf, &three(), 1.0, 400.0).is_ok(), "notes are written");
    }
}

#[test]
fn notes_are_added_as_an_incremental_update() {
    let mut d = doc_with(Vec::new(), 72.0);
    let plain = pdf_of(&d);
    assert!(!plain.windows(7).any(|w| w == b"/Annots"), "no notes, no annotations");
    d.notes = three();
    let with = pdf_of(&d);
    assert!(with.starts_with(&plain), "the writer's own bytes stay as they were");
    assert!(with[plain.len()..].windows(5).any(|w| w == b"/Prev"));
    // Another reader opens it and still sees one page.
    assert_eq!(lopdf::Document::load_mem(&with).unwrap().get_pages().len(), 1);
}

#[test]
fn a_pdf_without_text_annotations_gives_no_notes() {
    let (notes, height) = read_notes(&pdf_of(&doc_with(Vec::new(), 72.0))).unwrap();
    assert!(notes.is_empty());
    assert_eq!(height, 400.0);
    // A link annotation is not a note.
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] >>");
    assert!(read_notes(&pdf).unwrap().0.is_empty());
}

#[test]
fn another_programs_text_annotation_is_read_from_the_crop_box() {
    // A literal (PDFDocEncoding) string, no popup, no colour, a crop box offset from the origin.
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (Check this) /T (Rev) >>");
    let (notes, height) = read_notes(&pdf).unwrap();
    assert_eq!(height, 700.0);
    assert_eq!(notes.len(), 1);
    let n = &notes[0];
    assert_eq!((n.text.as_str(), n.author.as_str()), ("Check this", "Rev"));
    // Crop box [50 50 550 750]: x from its left, y down from its top.
    assert_eq!(n.position, [100.0, 80.0]);
    assert_eq!(n.color, Note::default().color);
    assert!(n.modified.is_empty());
}

#[test]
fn hostile_or_truncated_input_never_panics() {
    let good = pdf_of(&doc_with(three(), 72.0));
    for cut in (0..good.len()).step_by(97).chain([good.len() - 1, good.len() - 30]) {
        let _ = read_notes(&good[..cut]);
    }
    for junk in [&b""[..], b"%PDF-1.7", b"%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 9 0 R >> endobj\ntrailer << /Root 1 0 R >>", b"not a pdf at all"] {
        let _ = read_notes(junk);
    }
    // Broken annotation entries are skipped.
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Text /Rect [1 2] /Contents 7 /C [1 (x) 2] >>");
    assert!(read_notes(&pdf).unwrap().0.is_empty(), "a text annotation without a usable /Rect is no note");
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents 7 /C [1 (x) 2] /Popup 99 0 R >>");
    let n = &read_notes(&pdf).unwrap().0[0];
    assert!(n.text.is_empty());
    assert_eq!(n.color, Note::default().color);
}

/// Without a usable `/Popup` a note stores none (all zero), wherever it is.
#[test]
fn a_note_without_a_usable_popup_stores_none() {
    for popup in ["", "/Popup 99 0 R", "/Popup << >>", "/Popup << /Rect [200 600 200 600] >>"] {
        let pdf = hand_made(format!("<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] {popup} >>").as_bytes());
        assert_eq!(read_notes(&pdf).unwrap().0[0].popup, [0.0; 4], "{popup}");
    }
}

/// The popup written for a note that stores none is in document pixels, like the rest, so it has
/// the same size on the canvas at any resolution.
#[test]
fn the_default_popup_is_in_document_pixels() {
    for dpi in [72.0, 300.0] {
        let note = Note { position: [92.0, 90.0], ..Default::default() };
        let (notes, _) = read_notes(&pdf_of(&doc_with(vec![note], dpi))).unwrap();
        let p = notes[0].popup.map(|v| v * f64::from(dpi) / 72.0);
        assert!(p.iter().zip([112.0, 110.0, 352.0, 250.0]).all(|(a, b)| (a - b).abs() < 1.0), "{dpi} ppi: {p:?}");
    }
}

/// Positions are on the page as a viewer shows it, turned by `/Rotate`, with its height.
#[test]
fn a_rotated_page_places_notes_as_it_is_shown() {
    // Crop box 500 × 700; the annotation is 100 from its left and 80 from its top, 20 × 20.
    let annot = b"<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Popup << /Rect [180 600 240 640] >> >>";
    for (rotate, height, position, popup) in [
        (90, 500.0, [600.0, 100.0], [550.0, 130.0, 590.0, 190.0]),
        (180, 700.0, [380.0, 600.0], [310.0, 550.0, 370.0, 590.0]),
        (270, 500.0, [80.0, 380.0], [110.0, 310.0, 150.0, 370.0]),
        (-90, 500.0, [80.0, 380.0], [110.0, 310.0, 150.0, 370.0]),
    ] {
        let (notes, got) = read_notes(&hand_made_page(&format!("/Rotate {rotate}"), b"[4 0 R]", annot)).unwrap();
        assert_eq!((got, notes[0].position, notes[0].popup), (height, position, popup), "/Rotate {rotate}");
    }
}

/// Another program's paragraphs are separated by CR; the app's by LF.
#[test]
fn line_breaks_are_read_as_lf() {
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (one\\rtwo\\r\\nthree\\nfour) >>");
    assert_eq!(read_notes(&pdf).unwrap().0[0].text, "one\ntwo\nthree\nfour");
}

/// A viewer shows neither hidden annotations nor a comment's review status as notes.
#[test]
fn hidden_annotations_and_status_records_are_skipped() {
    let comment = "<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (comment) /F 28 >>";
    for skipped in ["/F 30", "/F 2", "/F 32", "/State (Accepted) /StateModel (Review)"] {
        let hidden = format!("<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (status) {skipped} >>");
        let annots = format!("[4 0 R {hidden}]");
        let (notes, _) = read_notes(&hand_made_with(annots.as_bytes(), comment.as_bytes())).unwrap();
        assert_eq!(notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), ["comment"], "{skipped}");
    }
}

#[test]
fn grey_rgb_and_cmyk_colours_are_read() {
    let color = |c: &str| {
        let pdf = hand_made(format!("<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /C {c} >>").as_bytes());
        read_notes(&pdf).unwrap().0[0].color
    };
    assert_eq!(color("[0.5]").to_rgb(), [0.5; 3]);
    let [r, g, b] = color("[0 1 1 0]").to_rgb();
    assert!(r > g && r > b, "magenta and yellow ink make red: {r} {g} {b}");
    for other in ["[]", "[0 1]", "[0 0 0 0 0]", "[1 (x)]", "[1 (x) 2]"] {
        assert_eq!(color(other), Note::default().color, "{other}");
    }
}

/// One annotation may be listed any number of times: the notes and their text are bounded, not
/// only the file.
#[test]
fn more_notes_or_text_than_a_psd_holds_are_refused() {
    let limits = read_limits();
    let listed = |times: usize, contents: usize| {
        let annot = format!("<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents ({}) >>", "a".repeat(contents));
        read_notes(&hand_made_with(format!("[{}]", "4 0 R ".repeat(times)).as_bytes(), annot.as_bytes()))
    };
    assert_eq!(listed(limits.records, 1).unwrap().0.len(), limits.records);
    let mib = 1 << 20;
    assert_eq!(listed(limits.bytes / mib, mib).unwrap().0.len(), limits.bytes / mib);
    for refused in [listed(limits.records + 1, 1), listed(limits.bytes / mib + 1, mib), listed(1, limits.bytes + 1), listed(1, 3 * limits.bytes)] {
        let error = refused.unwrap_err();
        assert!(matches!(error, IoError::OverLimit(_)), "{error}");
    }
}

#[test]
fn a_refusal_to_open_for_memory_or_size_keeps_its_reason() {
    assert!(matches!(notes_open_error(craft_pdf::OpenError::Allocation), IoError::OutOfMemory(_)));
    let large = notes_open_error(craft_pdf::OpenError::InputLimit { limit: 123 });
    assert!(matches!(&large, IoError::OverLimit(m) if m.contains("123-byte")), "{large}");
    assert!(matches!(notes_open_error(craft_pdf::OpenError::BackendPanic), IoError::Unsupported(_)));
}

/// A one-page PDF (crop box [50 50 550 750] on a 600 × 800 page) whose page has `annot` as its
/// only annotation, with a correct cross-reference table.
fn hand_made(annot: &[u8]) -> Vec<u8> {
    hand_made_with(b"[4 0 R]", annot)
}

/// [`hand_made`] with the page's `/Annots` array written as `annots` (object 4 is the annotation).
fn hand_made_with(annots: &[u8], annot: &[u8]) -> Vec<u8> {
    hand_made_page("", annots, annot)
}

/// [`hand_made_with`] with `extra` entries in the page dictionary.
fn hand_made_page(extra: &str, annots: &[u8], annot: &[u8]) -> Vec<u8> {
    let head = format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /CropBox [50 50 550 750] {extra} /Annots ");
    let page = [head.as_bytes(), annots, b" >>"].concat();
    let objects: [&[u8]; 4] = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>", &page, annot];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    out
}

/// CodeRabbit on #14798: the shared writer may round the page's size, so the notes are placed by the page height as
/// written. A 1200 x 10 px canvas at 350 ppi is 2.057 pt high; read back on that canvas, a note at x = 1000 lands within
/// a pixel of where it was saved.
#[test]
fn a_note_on_a_very_short_wide_page_reads_back_where_it_was_saved() {
    let (w, h) = (1200_u32, 10_u32);
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let mut d = Document::new("strip.pdf", Size { width: w, height: h }, ColorMode::Rgb, SampleType::U8);
    let mut s = Surface::new(fmt);
    let px: Vec<f32> = [1.0, 1.0, 1.0, 1.0].iter().copied().cycle().take((w * h * 4) as usize).collect();
    s.write_region(Rect::from_xywh(0, 0, w, h), &px);
    d.layers = vec![Layer::new("Paper", LayerContent::Raster(s))].into();
    d.resolution_dpi = 350.0;
    d.notes = vec![Note { text: "far right".into(), position: [1000.0, 2.0], popup: [1020.0, 2.0, 1100.0, 9.0], ..Default::default() }];
    let (notes, page_height) = read_notes(&pdf_of(&d)).unwrap();
    let back_x = notes[0].position[0] * f64::from(h) / page_height;
    let back_y = notes[0].position[1] * f64::from(h) / page_height;
    assert!((back_x - 1000.0).abs() < 1.0, "x comes back as {back_x}, page height {page_height}");
    assert!((back_y - 2.0).abs() < 1.0, "y comes back as {back_y}, page height {page_height}");
}

/// CodeRabbit on #14798: an entry of `/Annots` that is not a dictionary (null, a number, a string, or a reference to
/// nothing) is skipped; the annotations after it are still read.
#[test]
fn an_unusable_annots_entry_does_not_end_the_notes() {
    let text = b"<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (kept) >>";
    for annots in [&b"[null 4 0 R]"[..], b"[42 4 0 R]", b"[(text) 4 0 R]", b"[9 0 R 4 0 R]", b"[null null 4 0 R]"] {
        let pdf = hand_made_with(annots, text);
        let (notes, _) = read_notes(&pdf).unwrap();
        assert_eq!(notes.len(), 1, "{}: the annotation after the unusable entry is read", String::from_utf8_lossy(annots));
        assert_eq!(notes[0].text, "kept");
    }
}

/// CodeRabbit on #14798: a string without a byte-order mark is PDFDocEncoding, which differs from
/// Latin-1 at 0x18–0x1F, 0x80–0x9E and 0xA0 (the euro sign, the dashes, curly quotes, …).
#[test]
fn bom_less_strings_are_read_as_pdfdocencoding() {
    // \240 = euro, \204 = em dash, \215/\216 = curly double quotes, \031 = caron, \351 = é as in Latin-1.
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (\\240 \\204 \\215x\\216 \\031 caf\\351) /T (A\\200B) >>");
    let (notes, _) = read_notes(&pdf).unwrap();
    assert_eq!(notes[0].text, "€ — “x” \u{2C7} café");
    assert_eq!(notes[0].author, "A\u{2022}B");
    assert_eq!(decode_text_string(&[0xFE, 0xFF, 0x00, 0x41]), "A", "a UTF-16 string is unchanged");
    assert_eq!(decode_text_string(&[0xEF, 0xBB, 0xBF, 0xC3, 0xA9]), "é", "a UTF-8 string is unchanged");
    assert_eq!(decode_text_string(b"plain ASCII"), "plain ASCII");
}

/// A hidden annotation and a review-status record (with a /StateModel) are no notes; PhotoCraft's own flags (28) are.
#[test]
fn hidden_annotations_and_status_records_are_not_notes() {
    let annots = |objects: &[&str]| {
        let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Annots [4 0 R 5 0 R 6 0 R 7 0 R] >>";
        let mut all: Vec<&str> = vec!["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", page];
        all.extend_from_slice(objects);
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in all.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", all.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", all.len() + 1).as_bytes());
        out
    };
    let pdf = annots(&[
        "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (shown) /F 28 >>",
        "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (hidden) /F 2 >>",
        "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (Accepted set by Rev) /F 30 /State (Accepted) /StateModel (Review) /IRT 4 0 R >>",
        "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (status without flags) /State (Marked) /StateModel (Marked) /IRT 4 0 R >>",
    ]);
    let (notes, _) = read_notes(&pdf).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].text, "shown");
}

/// CodeRabbit on #14798: what one PDF's notes may hold is bounded. A page lists one annotation as often as it likes, so
/// the count and the strings are limited, not only the file's size.
#[test]
fn too_many_or_too_long_notes_are_refused() {
    let limits = read_limits();
    let listed = |times: usize, contents: usize| {
        let annot = format!("<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents ({}) >>", "a".repeat(contents));
        read_notes(&hand_made_with(format!("[{}]", "4 0 R ".repeat(times)).as_bytes(), annot.as_bytes())).map(|(notes, _)| notes.len())
    };
    assert_eq!(listed(limits.records, 1).unwrap(), limits.records);
    assert!(listed(limits.records + 1, 1).is_err());
    let each = limits.bytes / 16;
    assert_eq!(listed(16, each).unwrap(), 16);
    assert!(listed(17, each).is_err());
}

/// A text annotation's line breaks come back as LF, whether the other program wrote CR, CRLF or LF.
#[test]
fn line_breaks_of_another_program_come_back_as_lf() {
    let pdf = hand_made(b"<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /Contents (one\\rtwo\\r\\nthree\\nfour) >>");
    let (notes, _) = read_notes(&pdf).unwrap();
    assert_eq!(notes[0].text, "one\ntwo\nthree\nfour");
}

/// /C with one number is grey, three RGB, four CMYK; an empty or other-length array is the default colour.
#[test]
fn grey_and_cmyk_colours_are_read() {
    let color = |c: &str| {
        let pdf = hand_made(format!("<< /Type /Annot /Subtype /Text /Rect [150 650 170 670] /C {c} >>").as_bytes());
        read_notes(&pdf).unwrap().0[0].color.to_rgb()
    };
    let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.0 / 512.0);
    assert!(near(color("[0.5]"), [0.5; 3]));
    assert!(near(color("[0.2 0.4 0.6]"), [0.2, 0.4, 0.6]));
    // Four numbers are ink amounts: no ink is lighter than full black, and magenta with yellow reads as red.
    let (white, black) = (color("[0 0 0 0]"), color("[0 0 0 1]"));
    assert!(white.iter().zip(black).all(|(w, b)| w > &b), "{white:?} {black:?}");
    let [r, g, b] = color("[0 1 1 0]");
    assert!(r > g && r > b, "magenta and yellow ink make red: {r} {g} {b}");
    let default = Note::default().color.to_rgb();
    for c in ["[]", "[0.1 0.2]", "[0.1 0.2 0.3 0.4 0.5]", "[1 (x) 2]"] {
        assert!(near(color(c), default), "{c}");
    }
}

/// A note without a usable popup gets the app's default popup, 240 x 140 document pixels, whatever the resolution.
#[test]
fn the_fallback_popup_is_240_by_140_document_pixels() {
    for dpi in [72.0, 300.0] {
        let note = Note { text: "no popup".into(), position: [100.0, 100.0], popup: [0.0; 4], ..Default::default() };
        let (notes, _) = read_notes(&pdf_of(&doc_with(vec![note], dpi))).unwrap();
        let s = f64::from(dpi) / 72.0;
        let p = notes[0].popup;
        assert!(((p[2] - p[0]) * s - 240.0).abs() < 1.0, "{dpi} ppi: width {:?}", p);
        assert!(((p[3] - p[1]) * s - 140.0).abs() < 1.0, "{dpi} ppi: height {:?}", p);
    }
}
