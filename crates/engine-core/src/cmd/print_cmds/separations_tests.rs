use std::io::Read as _;

use serde_json::json;

use super::*;

fn pdf_images(pdf: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut rest = pdf;
    let mut images = Vec::new();
    let image = b"/Subtype /Image";
    let stream = b">>\nstream\n";
    while let Some(start) = rest.windows(image.len()).position(|bytes| bytes == image) {
        rest = &rest[start..];
        let end = rest.windows(stream.len()).position(|bytes| bytes == stream).unwrap();
        let dict = std::str::from_utf8(&rest[..end]).unwrap();
        let color_space = dict.split_once("/ColorSpace ").unwrap().1.split(" /BitsPerComponent").next().unwrap();
        let length: usize = dict.split_once("/Length ").unwrap().1.trim().parse().unwrap();
        rest = &rest[end + stream.len()..];
        let mut samples = Vec::new();
        flate2::read::ZlibDecoder::new(&rest[..length]).read_to_end(&mut samples).unwrap();
        images.push((color_space.to_owned(), samples));
        rest = &rest[length..];
    }
    images
}

#[test]
fn separations_write_cyan_magenta_yellow_and_black_in_order() {
    let samples = vec![0, 255, 64, 128, 255, 32, 128, 0];
    let page = PrintPage {
        paper: (612.0, 792.0),
        image: PrintImage { width: 2, height: 1, channels: 4, data: samples.clone(), icc: None },
        rect: (4.0, 5.0, 2.0, 1.0),
        marks: Marks::default(),
        description: None,
        label: None,
        emulsion_down: false,
        style: PageStyle::default(),
    };
    let separated = print_pdf_pages(&page, true);
    let structure = String::from_utf8_lossy(&separated);
    assert!(structure.contains("/Kids [3 0 R 6 0 R 9 0 R 12 0 R] /Count 4"));
    assert_eq!(structure.matches("/MediaBox [0 0 612.00 792.00]").count(), 4);
    assert_eq!(pdf_images(&separated), [[255, 0], [0, 223], [191, 127], [127, 255]].map(|plate| ("/DeviceGray".to_owned(), plate.to_vec())));

    let composite = print_pdf(&page);
    assert!(String::from_utf8_lossy(&composite).contains("/Kids [3 0 R] /Count 1"));
    assert_eq!(pdf_images(&composite), [("/DeviceCMYK".to_owned(), samples)]);
}

#[test]
fn print_separations_dry_run_accepts_only_cmyk_without_spooling() {
    let dir = tempfile::tempdir().unwrap();
    for mode in ["cmyk", "rgb", "grayscale", "lab"] {
        let mut session = crate::session();
        session.execute("file.new", json!({"width": 5, "height": 4, "mode": mode})).unwrap();
        let path = dir.path().join(format!("{mode}.pdf"));
        let result = session.execute("file.print", json!({"colorHandling": "separations", "output": path, "send": false, "dryRun": true}));
        if mode == "cmyk" {
            let result = result.unwrap();
            assert_eq!(result["sent"], false);
            assert!(result["spooler"].is_null());
            let output = std::fs::read(path).unwrap();
            assert!(String::from_utf8_lossy(&output).contains("/Count 4"));
            let images = pdf_images(&output);
            assert_eq!(images.len(), 4);
            assert!(images.iter().all(|(space, samples)| space == "/DeviceGray" && samples.len() == 20));
        } else {
            assert!(result.unwrap_err().to_string().contains("separations needs a CMYK document"));
            assert!(!path.exists());
        }
    }
}

/// Separations write one grayscale page per process ink. A coloured background has no plates, so it is refused rather
/// than drawn as the same RGB fill on every page; white, the paper, still separates.
#[test]
fn separations_refuse_a_coloured_background() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 5, "height": 4, "mode": "cmyk"})).unwrap();
    let red = dir.path().join("red.pdf");
    let refused =
        session.execute("file.print", json!({"colorHandling": "separations", "backgroundColor": "#ff0000", "output": red, "send": false, "dryRun": true}));
    assert!(refused.unwrap_err().to_string().contains("backgroundColor"));
    assert!(!red.exists());
    let white = dir.path().join("white.pdf");
    session
        .execute("file.print", json!({"colorHandling": "separations", "backgroundColor": "#ffffff", "output": white, "send": false, "dryRun": true}))
        .unwrap();
    assert!(String::from_utf8_lossy(&std::fs::read(white).unwrap()).contains("/Count 4"));
}
