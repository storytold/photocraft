//! The document tab's profile mark asks `differs_from_working` every frame and the answer is cached. A working space
//! named by an ICC file must not keep a stale answer when that file is replaced (CodeRabbit on #16082).

use super::*;

#[test]
fn replacing_the_working_profile_file_drops_the_cached_answer() {
    // Removed with its guard, also when an assertion fails.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("working.icc");
    let srgb = Builtin::Srgb.profile().to_bytes();
    let p3 = Builtin::DisplayP3.profile().to_bytes();
    std::fs::write(&file, srgb.as_slice()).unwrap();

    let mut s = crate::session();
    s.color_mut().settings.working_rgb = file.to_string_lossy().into_owned();
    let tag = p3.clone();
    assert!(s.color().differs_from_working(ColorMode::Rgb, &tag), "Display P3 differs from the sRGB file");

    // The file now holds Display P3 (a different length, so the stamp moves even within one timestamp tick).
    std::fs::write(&file, p3.as_slice()).unwrap();
    assert!(!s.color().differs_from_working(ColorMode::Rgb, &tag), "the same tag matches the replaced file");

    // And back: a file that fails to read falls back to the built-in sRGB, and recovering it is noticed too.
    std::fs::remove_file(&file).unwrap();
    assert!(s.color().differs_from_working(ColorMode::Rgb, &tag), "an unreadable file falls back to sRGB");
    std::fs::write(&file, p3.as_slice()).unwrap();
    assert!(!s.color().differs_from_working(ColorMode::Rgb, &tag), "recovering the file is noticed");
}

/// The names of the built-in profiles are recognized without their punctuation. One that looks like a path is no file, and
/// nothing asks the system about it.
#[test]
fn a_built_in_name_that_looks_like_a_path_is_no_file() {
    let name = "/display/p3";
    assert!(Builtin::from_id(name) == Some(Builtin::DisplayP3) && !spec_is_path(name));
    let mut s = crate::session();
    s.color_mut().settings.working_rgb = name.into();
    assert_eq!(s.color().working(ColorMode::Rgb).description, Builtin::DisplayP3.profile().description);
    assert!(!spec_is_path(name) && spec_is_path("/display/other.icc"));
}

/// A CMYK profile without the tables that lead into it can't be converted to.
#[test]
fn a_profile_no_document_converts_to_is_no_working_space() {
    let s = crate::session();
    let whole = Builtin::CoatedFogra39.profile().to_bytes().to_vec();
    assert!(s.color().working_from_file(ColorMode::Cmyk, &whole).is_some());
    let mut broken = whole;
    for at in 0..broken.len() - 3 {
        if broken.get(at..at + 3) == Some(b"B2A") {
            broken[at] = b'X';
        }
    }
    assert!(Profile::parse(&broken).is_ok_and(|p| p.color_space == ColorSpace::Cmyk), "still a CMYK profile");
    assert!(s.color().working_from_file(ColorMode::Cmyk, &broken).is_none());
}

#[test]
fn a_working_file_requires_a_linkable_destination() {
    let mut profile = Builtin::GrayGamma22.profile().clone();
    profile.class = craft_cms::ProfileClass::Abstract;
    let bytes = profile.with_encoded_bytes().to_bytes();
    let parsed = Profile::parse(&bytes).unwrap();
    let s = crate::session();
    assert!(parsed.pcs_to_device(s.color().settings.intent()).is_ok(), "the file contains destination stages");
    assert!(s.color().working_from_file(ColorMode::Grayscale, &bytes).is_none());
}
