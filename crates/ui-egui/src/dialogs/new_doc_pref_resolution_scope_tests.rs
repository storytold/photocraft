//! #26008: which New Document presets follow Units & Rulers > Print Resolution and Screen Resolution. The rule is the
//! shared dialog's; these tests pick the cards of the installed dialog and press Create.

use egui_kittest::kittest::Queryable;

use crate::new_doc_remember_tests::{AppHarness, app, harness, open, press_create};

const PRINT: f64 = 250.0;
const SCREEN: f64 = 96.0;

/// The app with the two preferences set.
fn with_resolutions() -> AppHarness {
    let mut app = app();
    app.session.edit_prefs(|prefs| {
        prefs.units_and_rulers.print_resolution = PRINT;
        prefs.units_and_rulers.screen_resolution = SCREEN;
    });
    harness(app)
}

/// The size and resolution of the document that the card `card` of `tab` creates with the two preferences set.
fn created(tab: &str, card: &str) -> ((u32, u32), f64) {
    pick(&mut with_resolutions(), tab, card)
}

/// Opens New Document, picks the card `card` of `tab` (the only one with that name) and presses Create.
fn pick(h: &mut AppHarness, tab: &str, card: &str) -> ((u32, u32), f64) {
    let id = open(h);
    h.get_by_label(tab).click();
    h.run_steps(3);
    h.get_by_label_contains(card).click();
    h.run_steps(3);
    assert!(press_create(h, id), "{tab}, {card}: Create is enabled");
    let doc = &h.state().session.active().expect("a document was created").doc;
    ((doc.size.width, doc.size.height), f64::from(doc.resolution_dpi))
}

#[test]
fn print_and_photo_presets_keep_their_inches_at_the_print_resolution() {
    assert_eq!(created("Print", "Letter"), ((2125, 2750), PRINT), "8.5 x 11 in");
    assert_eq!(created("Photo", "Landscape, 6 x 4"), ((1500, 1000), PRINT), "6 x 4 in");
}

#[test]
fn film_presets_keep_their_pixels_at_the_screen_resolution() {
    assert_eq!(created("Film & Video", "HDTV 1080p"), ((1920, 1080), SCREEN));
}

#[test]
fn the_other_presets_keep_their_listed_size_and_resolution() {
    for (tab, card, size, resolution) in [
        ("Photo", "Default PhotoCraft Size", (2100, 1500), 300.0),
        ("Art & Illustration", "Postcard", (1200, 1800), 300.0),
        ("Art & Illustration", "720p", (1280, 720), 72.0),
        ("Web", "Web Minimum", (1024, 768), 72.0),
        ("Mobile", "Android 1080p", (1080, 1920), 72.0),
    ] {
        assert_eq!(created(tab, card), (size, resolution), "{tab}, {card}");
    }
}

/// The cards of the Recent tab are not part of the change: its default size still takes the Print Resolution.
#[test]
fn the_default_size_on_the_recent_tab_still_follows_the_print_resolution() {
    assert_eq!(created("Recent", "Default PhotoCraft Size"), ((1750, 1250), PRINT));
}

/// The Photo tab's default size is listed on Recent under the default's name, so Recent's own default size, which would
/// take the Print Resolution, is not a second card of that name.
#[test]
fn recent_lists_one_default_size_after_the_photo_tabs_one_is_created() {
    let mut h = with_resolutions();
    let made = pick(&mut h, "Photo", "Default PhotoCraft Size");
    assert_eq!(pick(&mut h, "Recent", "Default PhotoCraft Size"), made);
}
