//! Edit › Preferences › Units & Rulers › New Document Preset Resolutions (#26007): Print and Screen Resolution each have
//! a unit, and the File › New presets that follow one open and read in it.

use craft::settings::testing::MemoryFiles;
use craft::settings::{Location, OpenOptions, SettingsStore};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_engine::prefs::{PresetResolutionUnit, SavedPrefs, SavedPrefsExt, UnitsAndRulers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_doc_remember_tests::{app, harness, open, press_create};
use crate::prefs_ui::{apply_window, open_preferences, save_preferences};

type H = Harness<'static, Box<PhotocraftApp>>;
type Files = std::sync::Arc<MemoryFiles>;

fn preferences(files: &Files) -> H {
    let options = OpenOptions::new(Location::Dir("/memory/photocraft".into())).debounce(std::time::Duration::ZERO).files(files.clone());
    let services = crate::Services { settings: Some(SettingsStore::<SavedPrefs>::open_with(options)), ..Default::default() };
    let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services);
        app.session.execute("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        open_preferences(&mut app, "unitsAndRulers");
        app
    });
    h.run_steps(4);
    h
}

/// Print and Screen Resolution as the page shows them, each with its unit.
fn shown(h: &H) -> [(String, String); 2] {
    ["Print Resolution", "Screen Resolution"].map(|label| {
        let number = h
            .query_all_by_role(Role::SpinButton)
            .map(|node| node.accesskit_node())
            .find(|node| node.label().is_some_and(|name| name.trim_end_matches(':') == label))
            .and_then(|node| node.value())
            .unwrap_or_else(|| panic!("no number field {label}"));
        let unit = h.get_by_role_and_label(Role::ComboBox, &format!("{label} Unit")).accesskit_node().value().unwrap_or_default();
        (number, unit)
    })
}

fn row(number: &str, unit: &str) -> (String, String) {
    (number.into(), unit.into())
}

fn pick(h: &mut H, select: &str, entry: &str) {
    h.get_by_role_and_label(Role::ComboBox, select).click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ListBoxOption, entry).click();
    h.run_steps(4);
}

fn stored(h: &H) -> UnitsAndRulers {
    h.state().session.prefs().units_and_rulers.clone()
}

#[test]
fn a_new_unit_keeps_the_number_and_is_shown_again() {
    let files = Files::new(MemoryFiles::new());
    let mut h = preferences(&files);
    assert_eq!(shown(&h), [row("300", "Pixels/Inch"), row("72", "Pixels/Inch")]);
    pick(&mut h, "Print Resolution Unit", "Pixels/Centimeter");
    assert_eq!(shown(&h), [row("300", "Pixels/Centimeter"), row("72", "Pixels/Inch")], "the number stays and Screen Resolution keeps its unit");
    assert_eq!(stored(&h), UnitsAndRulers::default(), "nothing is stored before the edits are applied");
    apply_window(h.state_mut()).unwrap();
    let saved = stored(&h);
    assert_eq!((saved.print_resolution, saved.print_resolution_unit), (300.0, PresetResolutionUnit::PixelsPerCentimeter));
    save_preferences(h.state_mut()).unwrap();

    let mut reopened = preferences(&files);
    assert_eq!(shown(&reopened), [row("300", "Pixels/Centimeter"), row("72", "Pixels/Inch")]);
    pick(&mut reopened, "Print Resolution Unit", "Pixels/Inch");
    pick(&mut reopened, "Screen Resolution Unit", "Pixels/Centimeter");
    assert_eq!(shown(&reopened), [row("300", "Pixels/Inch"), row("72", "Pixels/Centimeter")]);
}

#[test]
fn settings_from_before_the_units_stay_in_pixels_per_inch() {
    let mut session = photocraft_engine::Session::new();
    let invalid = session.load_prefs_json(r#"{"unitsAndRulers":{"printResolution":250,"screenResolution":96}}"#).unwrap();
    assert!(invalid.is_empty(), "{invalid:?}");
    let units = &session.prefs().units_and_rulers;
    assert_eq!((units.print_resolution, units.print_resolution_unit), (250.0, PresetResolutionUnit::PixelsPerInch));
    assert_eq!((units.screen_resolution, units.screen_resolution_unit), (96.0, PresetResolutionUnit::PixelsPerInch));
}

/// The presets that follow a resolution are made at its ppi and their cards read the number in its unit.
#[test]
fn presets_open_at_the_resolution_in_its_unit() {
    // Print unit, screen unit; a print and a screen card with its tab, size line, pixels and ppi.
    let cases = [
        (
            "cm",
            "in",
            [
                ("Photo", "Portrait, 4 x 6", "4 × 6 in @ 250 ppcm", (2540, 3810), 635.0),
                ("Film & Video", "HDTV 720p", "1280 × 720 px @ 96 ppi", (1280, 720), 96.0),
            ],
        ),
        (
            "in",
            "cm",
            [
                ("Photo", "Portrait, 4 x 6", "4 × 6 in @ 250 ppi", (1000, 1500), 250.0),
                ("Film & Video", "HDTV 720p", "1280 × 720 px @ 96 ppcm", (1280, 720), 243.84),
            ],
        ),
    ];
    for (print, screen, cards) in cases {
        let mut app = app();
        app.run(
            "prefs.set",
            json!({"values": {
                "interface.language": "en",
                "unitsAndRulers.printResolution": 250, "unitsAndRulers.printResolutionUnit": print,
                "unitsAndRulers.screenResolution": 96, "unitsAndRulers.screenResolutionUnit": screen,
            }}),
        )
        .unwrap();
        let mut h = harness(app);
        for (tab, card, line, size, ppi) in cards {
            let id = open(&mut h);
            h.get_by_label(tab).click();
            h.run_steps(3);
            let node = h.get_by_label_contains(card);
            let name = node.accesskit_node().label().unwrap_or_default();
            assert!(name.contains(line), "{card} reads {name:?}, not {line:?}");
            node.click();
            h.run_steps(3);
            assert!(press_create(&mut h, id), "{card}: Create is enabled");
            let doc = &h.state().session.active().expect("a document was created").doc;
            assert_eq!(((doc.size.width, doc.size.height), doc.resolution_dpi), (size, ppi), "{card}");
        }
    }
}
