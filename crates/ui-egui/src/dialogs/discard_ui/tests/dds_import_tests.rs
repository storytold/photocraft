//! DDS Import on File › Open (#8632): the prompt a texture's alpha channel and mip chain
//! park behind, the answers it opens with, and the scripted `ddsAlphaChannel`/`ddsMipmaps` that
//! skip it.
use super::*;
use crate::dds_import_ui;
use craft::ui::runtime::drag::OsFile;
use egui_kittest::kittest::Queryable;
use photocraft_engine::jobs::OpenSource;
use photocraft_io::DdsImport;
use std::{cell::RefCell, rc::Rc};

/// A 16×8 RGBA DDS with a mip chain and an alpha channel: the conditional questions to ask.
fn dds_bytes() -> Vec<u8> {
    let img = photocraft_codecs::Image::from_u8(16, 8, photocraft_codecs::ChannelLayout::Rgba, [10, 20, 30, 200].repeat(16 * 8)).unwrap();
    photocraft_codecs::encode(
        &img,
        photocraft_codecs::Format::Dds,
        &photocraft_codecs::EncodeOptions {
            dds: photocraft_codecs::DdsOptions { compression: photocraft_codecs::DdsCompression::None, mipmaps: true },
            ..Default::default()
        },
    )
    .unwrap()
}

/// An app that opens synchronously, whose importer records the DDS answers it was asked with.
fn app_importing() -> (Prompted, Rc<RefCell<Option<DdsImport>>>) {
    let mut app = app_with_docs(0);
    app.background_jobs = false;
    let chosen = Rc::new(RefCell::new(None));
    let seen = chosen.clone();
    app.services.import = Some(Box::new(move |name: &str, _b: &[u8], opts: &photocraft_io::ImportOptions| {
        *seen.borrow_mut() = Some(opts.dds);
        Ok((
            photocraft_doc::Document::new(name, photocraft_geom::Size::new(16, 8), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8),
            Vec::new(),
        ))
    }));
    let h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(800.0, 600.0)).build_ui_state(
        |ui, app| {
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    (h, chosen)
}

/// Opening a mip-mapped DDS asks first; OK opens with what was answered, nothing before.
#[test]
fn opening_a_dds_texture_asks_about_alpha_and_mipmaps() {
    let (mut h, chosen) = app_importing();
    h.state_mut().open_file("textures/skin.dds", &dds_bytes()).unwrap();
    h.run_steps(2);
    let p = h.state().dds_imports.front().expect("parked");
    assert_eq!(p.name, "skin.dds");
    assert_eq!((p.info.width, p.info.height), (16, 8));
    assert!(p.info.levels > 1 && p.info.alpha);
    assert!(chosen.borrow().is_none(), "nothing is decoded before the answer");
    assert!(h.state_mut().open_file("textures/other.dds", &dds_bytes()).is_ok(), "later opens queue behind");

    // The first click on a just-opened modal only brings its layer to the front.
    h.get_by_label("DDS Import").click();
    h.run_steps(2);
    h.get_by_label("Mipmaps as separate layers").click();
    h.run_steps(2);
    h.get_by_label("Load transparency as alpha channel").click();
    h.run_steps(2);
    assert!(h.state().dds_imports.front().unwrap().options.alpha_as_channel, "alpha as a channel");
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(*chosen.borrow(), Some(DdsImport { alpha_as_channel: true, mips_as_layers: true, ..Default::default() }));
    assert!(h.state().dds_imports.front().is_some(), "the queued open asks next");
}

/// Cancel drops the open; the importer never runs.
#[test]
fn cancelling_the_dds_prompt_drops_the_open() {
    let (mut h, chosen) = app_importing();
    h.state_mut().open_file("t.dds", &dds_bytes()).unwrap();
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().dds_imports.is_empty());
    assert!(chosen.borrow().is_none());
    assert_eq!(h.state().ui.status, "Open cancelled");
}

/// A dropped file as the drop targets hand it over: bytes in hand, no path.
fn dropped(name: &str, bytes: Vec<u8>) -> OsFile {
    let mut f = OsFile::default();
    f.name = name.to_string();
    f.bytes = Some(bytes.into());
    f
}

/// A DDS dropped on a tab slot keeps it through the prompt: the answered file opens there and
/// files dropped with it take the slots after.
#[test]
fn a_dds_dropped_on_a_tab_slot_opens_there_once_answered() {
    let (mut h, _chosen) = app_importing();
    let ctx = egui::Context::default();
    let app = h.state_mut();
    app.open_bytes("canvas.psd", b"x").unwrap();
    app.open_dropped(&ctx, vec![dropped("mip.dds", dds_bytes()), dropped("second.png", b"x".to_vec())], crate::file_open::DropTo::Slot(0));
    let names = |app: &PhotocraftApp| app.session.documents().iter().map(|d| d.doc.name.clone()).collect::<Vec<_>>();
    assert_eq!(app.dds_imports.front().and_then(|p| p.slot), Some(0), "the parked open keeps the drop's slot");
    assert_eq!(names(app), ["canvas.psd", "second.png"], "the next file took the slot after");
    h.run_steps(2);
    h.get_by_label("DDS Import").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(names(h.state()), ["mip.dds", "canvas.psd", "second.png"], "the answered file moved to its slot");
}

/// A DDS open parked behind the prompt counts as open: the same path asked for again doesn't
/// queue a second prompt that would open a second copy once answered.
#[test]
fn a_parked_dds_open_counts_as_already_open() {
    let (mut h, _chosen) = app_importing();
    let dir = std::env::temp_dir().join(format!("photocraft-dds-parked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mip.dds");
    std::fs::write(&file, dds_bytes()).unwrap();
    let path = file.to_string_lossy().to_string();
    let app = h.state_mut();
    app.open_path(&path).unwrap();
    app.open_path(&path).unwrap();
    assert_eq!(app.dds_imports.len(), 1, "the repeat found the parked open");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A DDS parked behind the prompt keeps its place in a set opened together: the file after it
/// opens at once, and the answered DDS lands before it — in name order — not at the end.
#[test]
fn a_parked_dds_keeps_its_place_in_an_open_together_set() {
    let (mut h, _chosen) = app_importing();
    let dir = std::env::temp_dir().join(format!("photocraft-dds-order-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dds = dir.join("a.dds");
    let png = dir.join("b.png");
    std::fs::write(&dds, dds_bytes()).unwrap();
    std::fs::write(&png, b"x").unwrap();
    let paths = [dds.to_string_lossy().to_string(), png.to_string_lossy().to_string()];
    let app = h.state_mut();
    app.open_paths(&paths);
    let names = |app: &PhotocraftApp| app.session.documents().iter().map(|d| d.doc.name.clone()).collect::<Vec<_>>();
    assert_eq!(app.dds_imports.front().and_then(|p| p.order.map(|o| o.seq)), Some(0), "the parked member holds its place");
    assert_eq!(names(app), ["b.png"], "the member after it opened at once");
    h.run_steps(2);
    h.get_by_label("DDS Import").click();
    h.run_steps(2);
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert_eq!(names(h.state()), ["a.dds", "b.png"], "the answered file moved to its place in the set");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ddsAlphaChannel`/`ddsMipmaps` on `file.open`/`file.openAs` answer without asking; a texture with
/// no mip chain and no alpha never asks.
#[test]
fn scripted_dds_import_answers_and_plain_textures_skip_the_prompt() {
    let (mut h, chosen) = app_importing();
    h.state_mut()
        .open_file_placed("t.dds", &dds_bytes(), None, None, Some(DdsImport { alpha_as_channel: true, mips_as_layers: true, ..Default::default() }))
        .unwrap();
    assert!(h.state().dds_imports.is_empty(), "answered opens don't ask");
    assert_eq!(*chosen.borrow(), Some(DdsImport { alpha_as_channel: true, mips_as_layers: true, ..Default::default() }));

    // Params parse to the same answers, and bad values are refused.
    assert_eq!(
        dds_import_ui::params(&json!({"ddsAlphaChannel": true, "ddsMipmaps": true})).unwrap(),
        Some(DdsImport { alpha_as_channel: true, mips_as_layers: true, ..Default::default() })
    );
    assert!(dds_import_ui::params(&json!({})).unwrap().is_none());
    assert!(dds_import_ui::params(&json!({"ddsAlphaChannel": 1})).is_err());
    assert!(dds_import_ui::params(&json!({"ddsMipmaps": "yes"})).is_err());

    // A single-level opaque texture has no choices to make.
    let img = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Gray, [128].repeat(16)).unwrap();
    let flat = photocraft_codecs::encode(&img, photocraft_codecs::Format::Dds, &photocraft_codecs::EncodeOptions::default()).unwrap();
    h.state_mut().open_file("flat.dds", &flat).unwrap();
    assert!(h.state().dds_imports.is_empty(), "nothing to ask");
}

/// The open documents' names.
fn doc_names(h: &Prompted) -> Vec<String> {
    h.state().session.documents().iter().map(|d| d.doc.name.clone()).collect()
}

/// A file opened by path in the background is probed for the prompt on the worker, not the
/// main thread (#8632): an ordinary file opens without ever asking, and a DDS with choices
/// parks behind the prompt and opens once it's answered.
#[test]
fn a_path_open_in_the_background_probes_on_the_worker() {
    let temp = tempfile::tempdir().unwrap();
    // An untagged PNG: an open that decodes with nothing to ask.
    let plain = photocraft_doc::Document::with_background(
        "t",
        photocraft_geom::Size::new(8, 8),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.2, 0.6, 0.9, 1.0),
    );
    let png = temp.path().join("plain.png");
    std::fs::write(&png, photocraft_io::export(&plain, "t.png", &Default::default()).unwrap().bytes).unwrap();
    let dds = temp.path().join("mip.dds");
    std::fs::write(&dds, dds_bytes()).unwrap();
    let mut h = crate::profile_open_tests::harness(true);

    h.state_mut().open_path(&png.to_string_lossy()).unwrap();
    crate::profile_open_tests::settle(&mut h);
    assert!(h.state().dds_imports.is_empty(), "nothing is asked of an ordinary file");
    assert_eq!(doc_names(&h), ["plain.png"]);

    h.state_mut().open_path(&dds.to_string_lossy()).unwrap();
    crate::profile_open_tests::settle(&mut h);
    assert_eq!(h.state().dds_imports.front().map(|p| p.name.as_str()), Some("mip.dds"), "the probe's open parked");
    assert_eq!(doc_names(&h), ["plain.png"], "nothing decoded before the answer");
    h.run_steps(2);
    h.get_by_label("OK").click();
    crate::profile_open_tests::settle(&mut h);
    assert_eq!(doc_names(&h), ["plain.png", "mip.dds"], "the answered open finished in the background");
}

/// Cancelling a parked background open drops it: no document, and the set it was part of
/// settles instead of waiting on a prompt that's gone.
#[test]
fn a_background_dds_open_cancelled_drops_the_open() {
    let temp = tempfile::tempdir().unwrap();
    let dds = temp.path().join("mip.dds");
    std::fs::write(&dds, dds_bytes()).unwrap();
    let mut h = crate::profile_open_tests::harness(true);
    h.state_mut().open_paths(&[dds.to_string_lossy().to_string()]);
    crate::profile_open_tests::settle(&mut h);
    assert!(h.state().dds_imports.front().is_some(), "the probe's open parked");
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    crate::profile_open_tests::settle(&mut h);
    assert!(h.state().dds_imports.is_empty() && doc_names(&h).is_empty(), "the cancelled open opened nothing");
    assert!(h.state().jobs.batches.is_empty(), "the open's set settled with it");
}

/// An open refused at the background job limit keeps its scripted DDS answers in the queue
/// (#23908): when it starts it opens with them instead of asking again.
#[test]
fn a_queued_open_keeps_its_dds_answers() {
    let temp = tempfile::tempdir().unwrap();
    let dds = temp.path().join("mip.dds");
    std::fs::write(&dds, dds_bytes()).unwrap();
    let mut h = crate::profile_open_tests::harness(true);
    let app = h.state_mut();
    app.jobs.pending_opens.push_back(crate::jobs_ui::PendingOpen {
        path: dds.to_string_lossy().to_string(),
        order: None,
        dds: Some(DdsImport { mips_as_layers: true, ..Default::default() }),
    });
    app.drain_pending_opens();
    crate::profile_open_tests::settle(&mut h);
    assert!(h.state().dds_imports.is_empty(), "answered opens don't ask");
    let st = h.state().session.documents().iter().find(|d| d.doc.name == "mip.dds").expect("the queued open finished");
    assert!(st.doc.layers.len() > 1, "the queued open kept its mip-answer: one layer per mip level");
}

/// The prompt queue is bounded: parked opens hold their file until answered, so a run of them
/// is refused rather than kept without limit.
#[test]
fn a_full_prompt_queue_refuses_the_open() {
    let (mut h, _chosen) = app_importing();
    let info = photocraft_io::DdsInfo { width: 16, height: 8, levels: 2, alpha: true, compression: None };
    let source = |i: usize| OpenSource::Path(format!("/textures/{i}.dds"));
    let mut refused = None;
    for i in 0..64 {
        match dds_import_ui::park(h.state_mut(), format!("{i}.dds"), None, source(i), info, None, None) {
            Ok(()) => {}
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    assert!(refused.is_some(), "a bounded queue refuses");
    assert!(h.state().dds_imports.len() < 64, "the refused opens were not parked");
}
