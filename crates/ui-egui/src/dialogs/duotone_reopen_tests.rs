//! #29005: Duotone on a Duotone document opens at that document's type, and OK keeps its inks.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_color::ColorMode;
use photocraft_doc::{Duotone, DuotoneInk};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_doc_remember_tests::app;

const CMD: &str = "image.mode.duotone";

fn passes(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// Opens the dialog and returns it with the type it shows.
fn open(app: &mut PhotocraftApp) -> (DialogId, String) {
    let id = super::open(app, CMD).unwrap();
    passes(app);
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the hosted dialog").fields();
    (id, fields.text("type").unwrap().to_owned())
}

/// OK, with another type chosen first when `kind` names one. A row that the larger type adds starts empty (#29009), so
/// it gets a colour and a name first.
fn ok(app: &mut PhotocraftApp, id: DialogId, kind: Option<&str>) {
    let ctx = app.ctx().clone();
    if let Some(kind) = kind {
        app.framework.dialogs.set_json_field(&ctx, id, "type", json!(kind)).unwrap();
        passes(app);
        let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the hosted dialog").fields().clone();
        for i in 1..=4 {
            if i <= super::super::duotone_dialog::live(&fields) && super::super::duotone_dialog::row(&fields, i).color.is_none() {
                app.framework.dialogs.set_json_field(&ctx, id, &format!("ink{i}Color"), json!("#808080")).unwrap();
                app.framework.dialogs.set_json_field(&ctx, id, &format!("ink{i}Name"), json!(format!("Gray {i}"))).unwrap();
            }
        }
    }
    let _ = crate::dialogs::confirm(app, &ctx, id);
    passes(app);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closed the dialog");
}

fn duotone(app: &PhotocraftApp) -> Duotone {
    app.session.active().unwrap().doc.duotone.clone().unwrap()
}

#[test]
fn duotone_reopens_at_the_documents_type_and_keeps_its_inks() {
    let mut app = app();
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "gray"})).unwrap();
    let (id, kind) = open(&mut app);
    assert_eq!(kind, "duotone");
    ok(&mut app, id, Some("monotone"));
    assert_eq!(duotone(&app).inks.len(), 1);

    // Two inks as a PSD brings them: a color finer than 8 bits per channel, a curve and the file's own ink data.
    let mut black = DuotoneInk::new("MyBlack", [0.0; 3]);
    black.curve[1].output = 0.6;
    let own = Duotone { inks: vec![black, DuotoneInk::new("MyOrange", [1.0, 0.3337, 0.0])], psd_raw: Some(block(2)) };
    let read = own.clone();
    app.session
        .edit("inks", |doc, _| {
            doc.mode = ColorMode::Duotone;
            doc.duotone = Some(read);
            Ok(())
        })
        .unwrap();

    let (id, kind) = open(&mut app);
    assert_eq!(kind, "duotone", "the document's type, not the Monotone confirmed last");
    ok(&mut app, id, None);
    assert_eq!(duotone(&app), own, "OK without a change keeps the inks and their PSD data");

    let (id, _) = open(&mut app);
    ok(&mut app, id, Some("tritone"));
    let three = duotone(&app);
    assert_eq!(three.inks.len(), 3);
    // The rows send their colours as #rrggbb, so the finer orange comes back to the nearest 8-bit value.
    for (kept, own) in three.inks[..2].iter().zip(&own.inks) {
        assert_eq!((&kept.name, &kept.curve), (&own.name, &own.curve));
        assert!(kept.color.iter().zip(own.color).all(|(a, b)| (a - b).abs() <= 0.5 / 255.0), "{kept:?} {own:?}");
    }
    assert_eq!(three.inks[2].name, "Gray 3", "the new row's ink");
    assert!(three.psd_raw.is_none(), "the PSD data describes two inks");

    let (id, kind) = open(&mut app);
    assert_eq!(kind, "tritone");
    ok(&mut app, id, Some("monotone"));
    assert_eq!(duotone(&app).inks[..], three.inks[..1]);
}

/// A PSD Duotone block of the given length stating `inks` inks (version 1, the rest empty).
fn block(inks: u8) -> std::sync::Arc<[u8]> {
    let mut raw = vec![0u8; 524];
    raw[1] = 1;
    raw[3] = inks;
    raw.into()
}

#[test]
fn uninterpreted_psd_data_is_not_kept_for_a_stand_in_ink() {
    let mut app = app();
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "gray"})).unwrap();
    // As the importer leaves an uninterpreted two-ink file: one stand-in ink beside the file's own block.
    let stand_in = Duotone { inks: vec![DuotoneInk::new("Black", [0.0; 3])], psd_raw: Some(block(2)) };
    app.session
        .edit("inks", |doc, _| {
            doc.mode = ColorMode::Duotone;
            doc.duotone = Some(stand_in);
            Ok(())
        })
        .unwrap();
    app.run(CMD, json!({"type": "monotone"})).unwrap();
    assert!(duotone(&app).psd_raw.is_none(), "the block states two inks, the document one");

    // A block that does state one ink is kept for one.
    let one = Duotone { inks: vec![DuotoneInk::new("Black", [0.0; 3])], psd_raw: Some(block(1)) };
    app.session
        .edit("inks", |doc, _| {
            doc.duotone = Some(one);
            Ok(())
        })
        .unwrap();
    app.run(CMD, json!({"type": "monotone"})).unwrap();
    assert_eq!(duotone(&app).psd_raw, Some(block(1)));
}

#[test]
fn a_grayscale_document_still_opens_at_the_last_confirmed_type() {
    let mut app = app();
    let gray = json!({"width": 8, "height": 8, "mode": "gray"});
    app.run("file.new", gray.clone()).unwrap();
    app.run(CMD, json!({"type": "duotone"})).unwrap();
    let (id, _) = open(&mut app);
    ok(&mut app, id, Some("quadtone"));
    app.run("file.new", gray).unwrap();
    assert_eq!(open(&mut app).1, "quadtone");
}
