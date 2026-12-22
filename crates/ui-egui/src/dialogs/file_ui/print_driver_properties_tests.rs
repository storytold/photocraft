//! #21486: Print's Properties… opens the printer driver's own settings for the job (paper type, quality, borderless),
//! and the settings chosen there go with the print. A stand-in takes the driver dialog's place.

use std::{num::NonZeroIsize, sync::Arc};

use craft::print::ui::HostedPrint;
use craft::ui::dialog::DialogId;
use photocraft_engine::print_cmds::PrintExt as _;
use serde_json::{Value, json};

use super::print::{driver_properties, print_params};
use super::tests::{app, pass};
use super::{open_print, take};
use crate::PhotocraftApp;

/// Synthetic driver settings: a DEVMODEW of 220 bytes plus 16 private driver bytes, each a `seed` pattern so two sets
/// differ, with `dmFields` saying only the paper size is set.
fn driver_settings(seed: u8) -> craft_print::rgb::DevMode {
    let mut b: Vec<u8> = (0..236usize).map(|i| (i as u8).wrapping_add(seed)).collect();
    b[68..70].copy_from_slice(&220u16.to_le_bytes());
    b[70..72].copy_from_slice(&16u16.to_le_bytes());
    b[72..76].copy_from_slice(&0x2u32.to_le_bytes());
    craft_print::rgb::DevMode::from_bytes(b).expect("valid driver settings")
}

/// Print opened over two listed printers, "Studio" the default and chosen.
fn opened() -> (Box<PhotocraftApp>, DialogId) {
    let mut app = app();
    let listed = |name: &str, default| craft::print::Printer { name: name.into(), default, two_sided: None, description: String::new() };
    *app.session.printer_source_mut() = Some(Arc::new(move || vec![listed("Studio", true), listed("Office", false)]));
    let id = open_print(&mut app);
    turn(&mut app);
    (app, id)
}

/// One pass of the dialogs and of the app's taker. The spooler is held around the taker only, where the printer list
/// is asked for, so another print test holding it cannot leave the dialog without its list, and the passes between
/// leave it free for the other print tests of this binary.
fn turn(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    pass(app);
    photocraft_engine::print_cmds::with_spooler(|| take(app, &ctx));
    pass(app);
}

/// Properties… with `driver` standing in for the driver's dialog. The spooler is held around the call only (the call
/// takes it again on the same thread), so another print test of this binary holding it cannot skip the stand-in.
fn properties(app: &mut PhotocraftApp, driver: impl FnOnce(&mut craft_print::Job) -> Result<bool, craft_print::Error>) {
    let parent = NonZeroIsize::new(42).unwrap();
    photocraft_engine::print_cmds::with_spooler(|| {
        driver_properties(app, Some(parent), |job, owner| {
            assert_eq!(owner, parent, "the driver's dialog is owned by the Print window");
            driver(job)
        });
    });
}

/// The driver settings the print would hand the driver.
fn printed_settings(app: &mut PhotocraftApp, id: DialogId) -> Value {
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("Print is open");
    print_params(dialog.fields())["printerSettings"].clone()
}

#[test]
fn settings_chosen_in_properties_go_with_the_print_and_reopen_there() {
    let (mut app, id) = opened();
    let chosen = driver_settings(7);
    let mut asked = None;
    properties(&mut app, |job| {
        asked = Some((job.printer.clone(), job.driver_settings.is_some()));
        job.driver_settings = Some(craft_print::DriverSettings::new("Studio", chosen.clone()));
        Ok(true)
    });
    assert_eq!(asked, Some((Some("Studio".to_string()), false)), "the chosen printer's dialog, on the driver's own settings");
    assert_eq!(printed_settings(&mut app, id), json!(chosen.to_hex()), "the print takes the chosen settings");

    let mut reopened = None;
    properties(&mut app, |job| {
        reopened = job.driver_settings.as_ref().map(|s| (s.printer().to_string(), s.dev_mode().to_hex()));
        Ok(false)
    });
    assert_eq!(reopened, Some(("Studio".to_string(), chosen.to_hex())), "Properties… opens on the settings chosen before");
    assert_eq!(printed_settings(&mut app, id), json!(chosen.to_hex()), "Cancel keeps them");
}

#[test]
fn a_driver_dialog_that_fails_keeps_the_earlier_settings() {
    let (mut app, id) = opened();
    let chosen = driver_settings(3);
    properties(&mut app, |job| {
        job.driver_settings = Some(craft_print::DriverSettings::new("Studio", chosen.clone()));
        Ok(true)
    });
    properties(&mut app, |job| {
        job.driver_settings = Some(craft_print::DriverSettings::new("Studio", driver_settings(9)));
        Err(craft_print::Error::Spool("the printer driver's settings dialog could not be shown".into()))
    });
    assert_eq!(printed_settings(&mut app, id), json!(chosen.to_hex()), "a failed dialog changes nothing");
}

#[test]
fn properties_without_a_parent_window_keeps_the_earlier_settings() {
    let (mut app, id) = opened();
    let chosen = driver_settings(3);
    properties(&mut app, |job| {
        job.driver_settings = Some(craft_print::DriverSettings::new("Studio", chosen.clone()));
        Ok(true)
    });
    driver_properties(&mut app, None, |_, _| panic!("must keep the ownerless driver dialog closed"));
    assert_eq!(printed_settings(&mut app, id), json!(chosen.to_hex()));
}

#[test]
fn driver_settings_stay_with_the_printer_they_were_chosen_for() {
    let (mut app, id) = opened();
    properties(&mut app, |job| {
        job.driver_settings = Some(craft_print::DriverSettings::new("Studio", driver_settings(5)));
        Ok(true)
    });
    let kept = printed_settings(&mut app, id);
    assert_ne!(kept, Value::Null, "the settings are kept for Studio");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "printer", json!("Studio")).unwrap();
    turn(&mut app);
    assert_eq!(printed_settings(&mut app, id), kept, "choosing Studio again keeps its settings");
    app.framework.dialogs.set_json_field(&ctx, id, "printer", json!("Office")).unwrap();
    turn(&mut app);
    assert_eq!(printed_settings(&mut app, id), Value::Null, "Office starts from its own driver settings");
}

/// Driver settings whose public part sets the paper as a driver writes it: `dmPaperSize` (`code`), and when `tenths`
/// is given, `dmPaperWidth` and `dmPaperLength` in tenths of a millimetre, each flagged in `dmFields`.
fn paper_settings(code: i16, tenths: Option<(i16, i16)>) -> craft_print::rgb::DevMode {
    let mut b = driver_settings(1).as_bytes().to_vec();
    let mut fields = 0x2u32; // DM_PAPERSIZE
    b[78..80].copy_from_slice(&code.to_le_bytes());
    if let Some((width, length)) = tenths {
        fields |= 0x4 | 0x8; // DM_PAPERLENGTH | DM_PAPERWIDTH
        b[80..82].copy_from_slice(&length.to_le_bytes());
        b[82..84].copy_from_slice(&width.to_le_bytes());
    }
    b[72..76].copy_from_slice(&fields.to_le_bytes());
    craft_print::rgb::DevMode::from_bytes(b).expect("valid driver settings")
}

/// The dialog's paper rows: the paper choice and its width and height in points.
fn paper_rows(app: &mut PhotocraftApp, id: DialogId) -> (String, f64, f64) {
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("Print is open");
    let f = dialog.fields();
    (f.text("paper").unwrap_or_default().to_string(), f.number("paperWidth").unwrap_or(0.0), f.number("paperHeight").unwrap_or(0.0))
}

/// Chooses `settings` in Properties… for Studio.
fn choose(app: &mut PhotocraftApp, settings: craft_print::rgb::DevMode) {
    properties(app, |job| {
        job.driver_settings = Some(craft_print::DriverSettings::new("Studio", settings));
        Ok(true)
    });
}

/// #23929: 10 × 15 cm chosen in the driver's Properties… becomes the layout's paper, at the driver's exact size (not
/// the 4 × 6 in paper 4.5-6.8 pt away), so `file.print` lays out the page the driver prints on.
#[test]
fn a_paper_chosen_in_properties_becomes_the_layout_paper() {
    let (mut app, id) = opened();
    assert_ne!(paper_rows(&mut app, id).0, "custom", "Print opens on a named paper");
    // A driver form of its own (a code past DMPAPER_USER) with the exact size in dmPaperWidth/dmPaperLength.
    choose(&mut app, paper_settings(300, Some((1000, 1500))));
    let (paper, w, h) = paper_rows(&mut app, id);
    assert_eq!(paper, "custom", "no named paper is 10 × 15 cm");
    assert!((w - 283.46).abs() < 0.01 && (h - 425.2).abs() < 0.01, "10 × 15 cm in points, got {w} × {h}");
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("Print is open");
    let printed = print_params(dialog.fields());
    assert_eq!(printed["paper"], json!([w, h]), "the print lays out the driver's paper");
}

/// A driver paper of a saved preset's size, up to the driver's rounding, shows as that preset.
#[test]
fn a_driver_paper_of_a_saved_presets_size_shows_as_the_preset() {
    let (mut app, id) = opened();
    app.run("file.print.paperPresets.save", json!({"name": "Photo 10 x 15", "width": 283.5, "height": 425.25})).unwrap();
    choose(&mut app, paper_settings(300, Some((1000, 1500))));
    turn(&mut app);
    assert_eq!(paper_rows(&mut app, id), ("preset:Photo 10 x 15".to_string(), 283.5, 425.25));
}

/// A standard paper the driver names by its `DMPAPER_` code alone shows as that named paper.
#[test]
fn a_standard_driver_paper_shows_by_its_name() {
    let (mut app, id) = opened();
    choose(&mut app, paper_settings(9, None)); // DMPAPER_A4
    assert_eq!(paper_rows(&mut app, id), ("a4".to_string(), 595.28, 841.89));
    choose(&mut app, paper_settings(1, None)); // DMPAPER_LETTER
    assert_eq!(paper_rows(&mut app, id), ("letter".to_string(), 612.0, 792.0));
}

/// Settings that say nothing usable about the paper (an unknown code alone, a zero or negative size) leave the
/// layout's paper as it was and still go with the print.
#[test]
fn driver_settings_without_a_usable_paper_keep_the_layout_paper() {
    let (mut app, id) = opened();
    let before = paper_rows(&mut app, id);
    for settings in [paper_settings(300, None), paper_settings(300, Some((0, 1500))), paper_settings(0, Some((-1000, -1500)))] {
        choose(&mut app, settings.clone());
        assert_eq!(paper_rows(&mut app, id), before, "the paper is kept");
        assert_eq!(printed_settings(&mut app, id), json!(settings.to_hex()), "the settings still go with the print");
    }
}
