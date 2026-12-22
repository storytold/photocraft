//! #26041: Functions › Negative prints the whole sheet inverted: paper, image, marks and texts.

use super::*;

/// Every inflated stream of a PDF, in order: the page content, then the image samples.
fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    const OPEN: &[u8] = b">>\nstream\n";
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = pdf[at..].windows(OPEN.len()).position(|w| w == OPEN) {
        let start = at + i + OPEN.len();
        let mut data = Vec::new();
        let _ = std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&pdf[start..]), &mut data);
        out.push(data);
        at = start;
    }
    out
}

/// A two-pixel RGB page with every mark, a description and a label.
fn page(negative: bool) -> PrintPage {
    PrintPage {
        paper: (612.0, 792.0),
        image: PrintImage { width: 2, height: 1, channels: 3, data: vec![255, 0, 0, 20, 140, 230], icc: None },
        rect: (200.0, 300.0, 144.0, 72.0),
        marks: Marks { corner_crop: true, center_crop: true, registration: true, ..Marks::default() },
        description: Some("Tide chart".into()),
        label: Some("Harbour".into()),
        emulsion_down: false,
        negative,
    }
}

/// The page content stream (the first stream) and the image samples (the second).
fn content_and_samples(pdf: &[u8]) -> (String, Vec<u8>) {
    let streams = streams(pdf);
    assert!(streams.len() >= 2 && !streams[1].is_empty(), "a page content and an image stream");
    (String::from_utf8_lossy(&streams[0]).into_owned(), streams[1].clone())
}

#[test]
fn negative_inverts_every_image_sample() {
    let (_, plain) = content_and_samples(&print_pdf(&page(false)));
    let (_, negative) = content_and_samples(&print_pdf(&page(true)));
    assert_eq!(plain.len(), negative.len());
    assert!(plain.iter().zip(&negative).all(|(a, b)| a + b == 255), "{plain:?} vs {negative:?}");
}

#[test]
fn negative_swaps_the_paper_and_the_ink() {
    let (plain, _) = content_and_samples(&print_pdf(&page(false)));
    let (negative, _) = content_and_samples(&print_pdf(&page(true)));
    // The paper is the first fill; the marks stroke and the texts fill in the ink's gray.
    assert!(plain.starts_with("q 1 g ") && negative.starts_with("q 0 g "), "paper:\n{plain}\n---\n{negative}");
    assert!(plain.contains("0 G") && !plain.contains("1 G"), "{plain}");
    assert!(negative.contains("1 G") && !negative.contains("0 G"), "the marks are white: {negative}");
    assert_eq!(plain.matches("Tf 0 g").count(), 2, "{plain}");
    assert_eq!(negative.matches("Tf 1 g").count(), 2, "the description and the label are white: {negative}");
}

#[test]
fn the_native_page_is_the_inverse_of_the_plain_one() {
    let plain = page_rgb(&page(false)).unwrap();
    let negative = page_rgb(&page(true)).unwrap();
    assert!(plain.iter().zip(&negative).all(|(a, b)| a + b == 255), "{plain:?} vs {negative:?}");
}

/// Prints the session's document to a PDF with `params` and returns it.
fn printed(s: &mut Session, params: Value) -> Vec<u8> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("photocraft-negative-{}-{n}.pdf", std::process::id()));
    let mut p = json!({"output": path.to_string_lossy(), "dryRun": true, "paper": "a4", "cornerCropMarks": true});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    s.execute("file.print", p).unwrap();
    let pdf = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(path);
    pdf
}

#[test]
fn file_print_takes_negative_and_without_it_prints_as_before() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "name": "Negative", "background": "#ff0000"})).unwrap();
    let default = content_and_samples(&printed(&mut s, json!({})));
    let off = content_and_samples(&printed(&mut s, json!({"negative": false})));
    let on = content_and_samples(&printed(&mut s, json!({"negative": true})));
    assert_eq!(default, off, "Negative off prints as without the parameter");
    assert_ne!(on.0, off.0, "Negative changes the page");
    assert!(on.1.iter().zip(&off.1).all(|(a, b)| a + b == 255), "a red area prints cyan");
    assert!(on.1.as_chunks::<3>().0.iter().all(|px| px[0] < px[1] && px[0] < px[2]), "a red area prints cyan: {:?}", &on.1[..3]);
}

/// The image samples of a 4 × 3 document of `mode`, filled with `background`, printed with `params`.
fn samples_of(mode: &str, background: &str, params: Value) -> Vec<u8> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 3, "mode": mode, "background": background})).unwrap();
    content_and_samples(&printed(&mut s, params)).1
}

/// Measured on #26791: a composite CMYK page is inverted by its visible colour, not by its inks, and carries an RGB image.
#[test]
fn a_cmyk_document_prints_the_negative_of_its_visible_colours() {
    for handling in ["printerManages", "noColorManagement"] {
        let params = |negative: bool| json!({"negative": negative, "colorHandling": handling});
        let red = samples_of("cmyk", "#ff0000", params(true));
        assert_eq!(red.len(), 4 * 3 * 3, "{handling}: the page carries an RGB image");
        assert!(red[0] < red[1] && red[0] < red[2], "{handling}: red prints cyan: {:?}", &red[..3]);
        let black = samples_of("cmyk", "#000000", params(true));
        assert!(black.iter().all(|v| *v > 180), "{handling}: black prints light: {:?}", &black[..3]);
        let paper = samples_of("cmyk", "#ffffff", params(true));
        assert!(paper.iter().all(|v| *v < 10), "{handling}: unprinted paper prints black: {:?}", &paper[..3]);
        assert_eq!(samples_of("cmyk", "#ff0000", params(false)).len(), 4 * 3 * 4, "{handling}: without Negative the inks go out as before");
    }
}

/// PhotoCraft Manages Colors to a CMYK printer profile ends in inks too: the negative is of what they look like.
#[test]
fn a_page_managed_to_a_cmyk_profile_prints_the_negative_of_its_visible_colours() {
    let managed = json!({"negative": true, "colorHandling": "photocraftManages", "printerProfile": "coated-cmyk"});
    let red = samples_of("rgb", "#ff0000", managed);
    assert_eq!(red.len(), 4 * 3 * 3, "an RGB image");
    assert!(red[0] < red[1] && red[0] < red[2], "red prints cyan: {:?}", &red[..3]);
}

#[test]
fn separations_print_their_plates_as_without_negative() {
    let mut cmyk = page(true);
    cmyk.image = PrintImage { width: 2, height: 1, channels: 4, data: vec![0, 255, 64, 128, 255, 32, 128, 0], icc: None };
    let mut plain = cmyk.clone_page();
    plain.negative = false;
    assert_eq!(print_pdf_pages(&cmyk, true), print_pdf_pages(&plain, true));
}

impl PrintPage {
    /// A field-by-field copy (the page type has no `Clone`).
    fn clone_page(&self) -> PrintPage {
        PrintPage {
            paper: self.paper,
            image: PrintImage {
                width: self.image.width,
                height: self.image.height,
                channels: self.image.channels,
                data: self.image.data.clone(),
                icc: self.image.icc.clone(),
            },
            rect: self.rect,
            marks: self.marks,
            description: self.description.clone(),
            label: self.label.clone(),
            emulsion_down: self.emulsion_down,
            negative: self.negative,
        }
    }
}
