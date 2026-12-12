//! #19302: Export As's status line writes the file size the way Image Size and Canvas Size do, with the shared
//! file-size formatter: the locale's decimal mark and unit names (`1,2 MB`), not a fixed `1.2M`.

use super::*;
use crate::app::framework::BuildApp as _;
use craft::ui::runtime::env::Env;
use photocraft_doc::{Color, SampleType, Size};

/// What the test exporter writes: over 1 MB, so the size has a decimal part (1.2 MB).
const BYTES: usize = 1_300_000;

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// An app with a small document whose exporter returns `BYTES` bytes and whose writer keeps nothing, after two frames
/// so the root env (and with it the number format) is the framework's. `region` gives the framework a host that writes
/// numbers like that region.
fn exporting(region: Option<&str>) -> H {
    let services =
        crate::Services { export: Some(Box::new(|_, _, _| Ok((vec![0; BYTES], Vec::new())))), write: Some(Box::new(|_, _| Ok(()))), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.session.add_document(Document::with_background("Harbor", Size::new(16, 12), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
    if let Some(region) = region {
        app.framework.use_number_region(region);
    }
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(400.0, 300.0)).build_app(|_, _| {}, app);
    h.run_steps(2);
    h
}

/// Exports the active document through `write_export` as PNG and returns the status line and the size as the root
/// env's units write it.
fn export(h: &mut H) -> (String, String) {
    let app = h.state_mut();
    let doc = app.session.active().unwrap().doc.clone();
    let profile = effective_source_profile(app, &doc);
    let mut f = Map::new();
    f.insert("format".into(), json!("png"));
    let out = write_export(app, &doc, &f, "/tmp/harbor.png", &profile).unwrap();
    assert_eq!(out["bytes"], json!(BYTES));
    let size = Env::of_root(app.ctx()).units().file_size(BYTES as u64);
    (app.ui.status.clone(), size)
}

#[test]
fn the_status_shows_the_size_as_the_shared_formatter_writes_it() {
    let mut h = exporting(None);
    let (status, size) = export(&mut h);
    assert!(status.contains(&format!("({size})")), "{status:?} should name the size {size:?}");
    assert!(!status.contains("1.2M)") && !status.contains("1,2M)"), "the old `1.2M` text is gone: {status:?}");
    let mark = Env::of_root(h.state().ctx()).format().separators().0;
    assert!(size.contains(mark), "a size over 1 MB has a decimal part in the locale's mark {mark:?}: {size:?}");
}

#[test]
fn a_decimal_comma_region_shows_a_comma() {
    let mut h = exporting(Some("de-DE"));
    let (status, size) = export(&mut h);
    assert_eq!(size, "1,2 MB", "the de-DE region writes a decimal comma");
    assert!(status.ends_with("(1,2 MB)"), "{status:?}");
}

#[test]
fn the_status_in_german_uses_the_german_units() {
    if !crate::i18n::needs_catalogs() {
        return;
    }
    let de = crate::i18n::Lang::from_code("de").unwrap();
    let _lang = crate::i18n::language_scope(de);
    let mut h = exporting(None);
    let (status, size) = export(&mut h);
    assert!(status.contains(&format!("({size})")), "{status:?} should name the size {size:?}");
}
