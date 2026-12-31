//! A plain PostScript `.ps` file (no `EPSF` marker) with a bounding box opens like an EPS (#30996).

use crate::import;

const BODY: &str = "%%BoundingBox: 0 0 200 100\n%%EndComments\n1 0 0 setrgbcolor\n0 0 200 100 rectfill\nshowpage\n";

fn ps(first_line: &str) -> Vec<u8> {
    format!("{first_line}\n{BODY}").into_bytes()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn plain_postscript_opens_like_eps() {
    let eps = import("a.eps", &ps("%!PS-Adobe-3.0 EPSF-3.0")).expect("eps opens");
    let plain = import("a.ps", &ps("%!PS-Adobe-3.0")).expect("plain postscript opens");
    assert_eq!((plain.document.size.width, plain.document.size.height), (833, 417));
    assert_eq!((plain.document.size.width, plain.document.size.height), (eps.document.size.width, eps.document.size.height));
    assert_eq!(plain.document.resolution_dpi, eps.document.resolution_dpi);
    assert_eq!(plain.document.resolution_dpi, 300.0);
    assert!(plain.source_read_only);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn plain_postscript_opens_without_the_extension() {
    let plain = import("drawing", &ps("%!PS-Adobe-3.0")).expect("detected by content");
    assert_eq!((plain.document.size.width, plain.document.size.height), (833, 417));
}

#[test]
fn postscript_without_a_bounding_box_is_an_error() {
    assert!(import("a.ps", b"%!PS-Adobe-3.0\n1 0 0 setrgbcolor\nshowpage\n").is_err());
    assert!(import("a.ps", b"%!PS-Adobe-3.0\n").is_err());
    assert!(import("a.ps", b"%!").is_err());
}

#[test]
fn text_that_is_not_postscript_is_still_refused() {
    assert!(import("notes.ps", b"just some notes\n%%BoundingBox: 0 0 200 100\n").is_err());
    assert!(import("notes.txt", b"hello world").is_err());
}

#[test]
fn eps_still_opens() {
    #[cfg(not(target_arch = "wasm32"))]
    assert!(import("a.eps", &ps("%!PS-Adobe-3.0 EPSF-3.0")).is_ok());
}
