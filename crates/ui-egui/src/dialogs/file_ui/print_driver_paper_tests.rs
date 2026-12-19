//! Print starts on the paper the chosen printer's driver is set to, as `file.print` refuses a layout on another one. A
//! stand-in answers for the drivers.

use std::{num::NonZeroIsize, sync::Arc};

use craft::print::ui::HostedPrint;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::FieldValue;
use photocraft_engine::print_cmds::PrintExt as _;
use serde_json::{Value, json};

use super::print::{driver_dialog, driver_properties, print_params};
use super::tests::{app, pass};
use super::{open_print, take};
use crate::PhotocraftApp;

/// Print opened over a printer for each of `pages` (its driver's page in points), the first the default, after a print
/// that kept `remembered`.
fn opened(pages: &'static [(&'static str, (f64, f64))], remembered: Value) -> (Box<PhotocraftApp>, DialogId) {
    let mut app = app();
    *app.session.printer_source_mut() = Some(Arc::new(move || {
        let listed = |(i, p): (usize, &(&str, _))| craft::print::Printer { name: p.0.into(), default: i == 0, two_sided: None, description: String::new() };
        pages.iter().enumerate().map(listed).collect()
    }));
    *app.session.driver_page_source_mut() = Some(Arc::new(move |name, _| pages.iter().find(|p| p.0 == name).map(|p| p.1)));
    app.session.file_menu.last_print = Some(remembered).filter(|r| !r.is_null());
    let id = open_print(&mut app);
    (app, id)
}

/// One frame with the spooler held, so another print test cannot keep the printer list from the dialog; then one more,
/// which has the list.
fn settle(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        pass(app);
        photocraft_engine::print_cmds::with_spooler(|| take(app, &ctx));
    }
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
}

/// The paper and orientation the dialog would print with.
fn layout(app: &mut PhotocraftApp, id: DialogId) -> (Value, Value) {
    let p = print_params(app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("Print is open").fields());
    (p["paper"].clone(), p["orientation"].clone())
}

const PHOTO: (f64, f64) = (288.0, 432.0);
const A4: (f64, f64) = (595.2, 842.29);

#[test]
fn print_opens_on_the_paper_the_printer_is_set_to() {
    for (pages, paper, orientation) in [
        (&[("Photo", PHOTO)] as &'static [_], json!("4x6"), "portrait"),
        (&[("Photo", (432.0, 288.0))], json!("4x6"), "landscape"),
        (&[("Photo", (283.46, 425.2))], json!([283.46, 425.2]), "portrait"),
    ] {
        let (mut app, id) = opened(pages, Value::Null);
        settle(&mut app);
        assert_eq!(layout(&mut app, id), (paper, json!(orientation)));
    }
}

#[test]
fn another_printer_brings_its_own_paper() {
    let (mut app, id) = opened(&[("Photo", PHOTO), ("Office", A4)], Value::Null);
    settle(&mut app);
    set(&mut app, id, "printer", json!("Office"));
    settle(&mut app);
    assert_eq!(layout(&mut app, id).0, "a4");
    set(&mut app, id, "printer", json!("Photo"));
    settle(&mut app);
    assert_eq!(layout(&mut app, id).0, "4x6");
}

#[test]
fn a_paper_chosen_by_hand_stays() {
    let (mut app, id) = opened(&[("Photo", PHOTO)], Value::Null);
    settle(&mut app);
    set(&mut app, id, "paper", json!("a5"));
    settle(&mut app);
    assert_eq!(layout(&mut app, id).0, "a5", "after the driver answered");

    let (mut app, id) = opened(&[("Photo", PHOTO)], Value::Null);
    set(&mut app, id, "paper", json!("a5"));
    settle(&mut app);
    assert_eq!(layout(&mut app, id).0, "a5", "before the printers were listed");
}

#[test]
fn remembered_settings_stay_when_the_driver_prints_them() {
    const PAGES: &[(&str, (f64, f64))] = &[("Photo", PHOTO)];
    let (mut app, id) = opened(PAGES, json!({"paper": "4x6", "orientation": "landscape"}));
    settle(&mut app);
    assert_eq!(layout(&mut app, id), (json!("4x6"), json!("landscape")), "the driver is turned to the layout");

    let (mut app, id) = opened(PAGES, json!({"paper": "a4", "orientation": "landscape"}));
    settle(&mut app);
    assert_eq!(layout(&mut app, id), (json!("4x6"), json!("portrait")), "the driver would refuse A4");
}

/// Driver settings on 4 x 6 in (`DMPAPER_` code 120) or A4 (code 9), with `quality` telling two sets apart.
fn settings(code: u8, quality: u8) -> craft_print::rgb::DevMode {
    let mut b = vec![0u8; 220];
    b[68..70].copy_from_slice(&220u16.to_le_bytes());
    b[72..76].copy_from_slice(&0x402u32.to_le_bytes()); // DM_PAPERSIZE | DM_PRINTQUALITY
    b[78] = code;
    b[90] = quality;
    craft_print::rgb::DevMode::from_bytes(b).expect("valid driver settings")
}

/// Properties… over a printer whose own settings are A4: `choose` is what the user does in the driver's dialog, from the
/// settings it opened on.
fn properties(app: &mut PhotocraftApp, choose: impl FnOnce(&craft_print::rgb::DevMode) -> Option<craft_print::rgb::DevMode>) {
    photocraft_engine::print_cmds::with_spooler(|| {
        driver_properties(app, NonZeroIsize::new(42), |job, _| {
            driver_dialog(job, false, |_, earlier| Ok(earlier.cloned().unwrap_or_else(|| settings(9, 0))), |_, seed| Ok(choose(seed)))
        });
    });
    settle(app);
}

#[test]
fn the_paper_chosen_in_properties_becomes_the_layout_paper() {
    let (mut app, id) = opened(&[("Photo", A4)], Value::Null);
    *app.session.driver_page_source_mut() = Some(Arc::new(|_, s| {
        let b = s.map(|s| s.as_bytes().to_vec()).unwrap_or_default();
        let (w, h) = if b.get(78) == Some(&120) { PHOTO } else { A4 };
        Some(if b.get(76) == Some(&2) { (h, w) } else { (w, h) })
    }));
    settle(&mut app);
    assert_eq!(layout(&mut app, id).0, "a4");

    properties(&mut app, |_| Some(settings(120, 0)));
    assert_eq!(layout(&mut app, id), (json!("4x6"), json!("portrait")));

    properties(&mut app, |opened_on| {
        assert_eq!(opened_on.as_bytes()[78], 120, "a second visit opens on the paper chosen before");
        let mut b = opened_on.as_bytes().to_vec();
        b[90] = 3;
        craft_print::rgb::DevMode::from_bytes(b).ok()
    });
    assert_eq!(layout(&mut app, id).0, "4x6", "another quality keeps the paper");

    properties(&mut app, |opened_on| photocraft_engine::print_cmds::turned_settings(opened_on, true).ok());
    assert_eq!(layout(&mut app, id), (json!("4x6"), json!("landscape")), "turned in the driver's dialog");

    set(&mut app, id, "paper", json!("a5"));
    settle(&mut app);
    properties(&mut app, |_| None);
    assert_eq!(layout(&mut app, id).0, "a5", "Cancel keeps a paper chosen by hand");
    properties(&mut app, |_| Some(settings(9, 1)));
    assert_eq!(layout(&mut app, id).0, "a4", "back to A4 in the driver");
}

#[test]
fn a_paper_chosen_right_after_properties_stays() {
    let (mut app, id) = opened(&[("Photo", PHOTO)], Value::Null);
    settle(&mut app);
    photocraft_engine::print_cmds::with_spooler(|| {
        driver_properties(&mut app, NonZeroIsize::new(42), |job, _| {
            driver_dialog(job, false, |_, _| Ok(settings(9, 0)), |_, _| Ok(photocraft_engine::print_cmds::turned_settings(&settings(120, 0), true).ok()))
        });
    });
    set(&mut app, id, "paper", json!("a5"));
    settle(&mut app);
    assert_eq!(layout(&mut app, id), (json!("a5"), json!("landscape")), "with the orientation chosen in Properties…");
}

/// A driver update can end settings chosen before: Properties… then opens on the printer's own.
#[test]
fn ok_replaces_settings_the_driver_no_longer_takes() {
    let (mut app, id) = opened(&[("Photo", PHOTO)], Value::Null);
    settle(&mut app);
    let (rejected, own) = (settings(120, 0), settings(9, 0));
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("Print is open");
    dialog.fields_mut().set("printerSettings", FieldValue::Text(rejected.to_hex()));
    for (ok, kept) in [(false, &rejected), (true, &own)] {
        photocraft_engine::print_cmds::with_spooler(|| {
            driver_properties(&mut app, NonZeroIsize::new(42), |job, _| {
                driver_dialog(job, false, |_, _| Ok(own.clone()), |_, seed| Ok(ok.then(|| seed.clone())))
            });
        });
        let fields = app.framework.dialogs.get_mut_by_id::<HostedPrint>(id).expect("Print is open").fields();
        let hex = fields.text("printerSettings").expect("driver settings");
        let held = craft_print::rgb::DevMode::from_hex(hex).expect("valid driver settings");
        assert_eq!(held.as_bytes()[78], kept.as_bytes()[78], "OK: {ok}");
    }
}

#[test]
fn a_driver_without_a_page_keeps_the_paper() {
    let (mut app, id) = opened(&[("Photo", (0.0, 0.0))], json!({"paper": "a5"}));
    settle(&mut app);
    assert_eq!(layout(&mut app, id).0, "a5");
}
