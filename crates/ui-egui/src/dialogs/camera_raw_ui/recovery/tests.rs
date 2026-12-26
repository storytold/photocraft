//! The record of an open review's unsaved changes: what is kept, when it goes, and what a later start gives back.
//! A "crash" here is an app dropped with its dialog open; the next start is a new app over the same private folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use photocraft_io::camera_raw_xmp::{self as xmp, Marks};
use serde_json::{Value, json};

use super::super::sync_tests::{kept, shown, ui};
use super::super::tests::raw_app;
use super::super::{filmstrip, menu, sidecar_path};
use super::{CameraRaw, Edited, LIVE, OFFERED, Offer, Photo, PhotocraftApp, hosted};

/// Raws in a folder of their own beside the app's private folder.
struct Shoot {
    dir: PathBuf,
    raws: Vec<String>,
    dng: Vec<u8>,
}

impl Drop for Shoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Shoot {
    fn new(tag: &str, photos: usize) -> (Self, Box<PhotocraftApp>, egui::Context) {
        let (app, dng) = raw_app();
        let dir = std::env::temp_dir().join(format!("photocraft-review-recovery-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("photos")).unwrap();
        let raws: Vec<String> = (0..photos).map(|i| dir.join("photos").join(format!("IMG_{i:04}.nef")).to_string_lossy().into_owned()).collect();
        for path in &raws {
            std::fs::write(path, &dng).unwrap();
            set_modified(path, 1_000_000_000);
        }
        let shoot = Shoot { dir, raws, dng };
        let (app, ctx) = shoot.started(app);
        (shoot, app, ctx)
    }

    fn folder(&self) -> PathBuf {
        self.dir.join("private")
    }

    /// A start of the app over this shoot's private folder.
    fn start(&self) -> (Box<PhotocraftApp>, egui::Context) {
        self.started(raw_app().0)
    }

    fn started(&self, mut app: Box<PhotocraftApp>) -> (Box<PhotocraftApp>, egui::Context) {
        app.services.raw_review_recovery = Some(self.folder());
        app.services.write_new = Some(Box::new(|path: &str, bytes: &[u8]| photocraft_format::atomic_write(Path::new(path), bytes).map_err(|e| e.to_string())));
        let ctx = app.ctx().clone();
        (app, ctx)
    }

    /// Opens every raw in the dialog, the first one shown.
    fn review(&self, app: &mut PhotocraftApp, ctx: &egui::Context) {
        for path in &self.raws {
            app.open_file(path, &self.dng).unwrap();
        }
        assert_eq!(app.raw_shelf.len(), self.raws.len());
        filmstrip::open_held(app, ctx, 0).unwrap();
    }

    /// Exposure +0.5 on the first photo, four stars and a label on the second, a delete mark on the third, then the
    /// record written as the next pass after a second would.
    fn edit(&self, app: &mut PhotocraftApp, ctx: &egui::Context) {
        ui(app, ctx, json!({"set": {"exposure": 0.5}})).unwrap();
        ui(app, ctx, json!({"set": {"show": 1}})).unwrap();
        ui(app, ctx, json!({"set": {"rating": 4}})).unwrap();
        ui(app, ctx, json!({"set": {"label": "approved"}})).unwrap();
        ui(app, ctx, json!({"set": {"show": 2}})).unwrap();
        ui(app, ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
        ui(app, ctx, json!({"set": {"show": 0}})).unwrap();
        super::save(app);
    }

    /// A review with the three changes of [`Self::edit`], left open as a crash leaves it.
    fn crashed(tag: &str) -> Self {
        let (shoot, mut app, ctx) = Self::new(tag, 3);
        shoot.review(&mut app, &ctx);
        shoot.edit(&mut app, &ctx);
        assert_eq!(shoot.record(LIVE).len(), 3);
        shoot
    }

    fn record(&self, file: &str) -> Vec<Photo> {
        super::read(&self.folder().join(file)).unwrap()
    }

    /// Nothing was written beside the photos, and each photo is as it was put there.
    fn untouched(&self) {
        let files: Vec<String> = std::fs::read_dir(self.dir.join("photos")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(files.len(), self.raws.len(), "only the photos are in their folder: {files:?}");
        for path in &self.raws {
            assert_eq!(std::fs::read(path).unwrap(), self.dng, "{path}");
        }
    }
}

fn set_modified(path: &str, seconds: u64) {
    std::fs::File::options().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)).unwrap();
}

fn frames(app: &mut PhotocraftApp, count: usize) {
    for _ in 0..count {
        crate::canvas::testing::frame(app);
    }
}

fn done(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<Value, String> {
    menu(app, ctx, "filter.cameraRaw", &json!({"ui": {"done": true}})).unwrap()?;
    for _ in 0..50 {
        crate::canvas::testing::frame(app);
        if let Some(reply) = app.raw_reply.take() {
            frames(app, 3);
            return reply;
        }
    }
    panic!("Done was never answered")
}

fn asked(app: &PhotocraftApp) -> bool {
    crate::dialogs::alerts::prompt_tagged::<Offer>(app).is_some()
}

fn exposure(value: f32) -> CameraRaw {
    let mut settings = CameraRaw::default();
    settings.exposure = value;
    settings
}

#[test]
fn the_unsaved_changes_of_an_open_review_are_recorded_and_nothing_else_is_written() {
    let (shoot, mut app, ctx) = Shoot::new("recorded", 4);
    shoot.review(&mut app, &ctx);
    super::save(&mut app);
    assert!(!shoot.folder().join(LIVE).exists(), "a review without changes leaves no record");
    shoot.edit(&mut app, &ctx);
    let record = shoot.record(LIVE);
    assert_eq!(record.iter().map(|photo| photo.path.as_str()).collect::<Vec<_>>(), shoot.raws[..3].iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(record[0].settings, Some(Edited { from: CameraRaw::default(), to: exposure(0.5) }), "settings survive the file as they were");
    assert!(record[0].rating == 0 && !record[0].delete);
    assert!(record[1].settings.is_none() && record[1].rating == 4 && record[1].label.is_some() && record[1].read_rating == 0);
    assert!(record[2].settings.is_none() && record[2].delete);
    shoot.untouched();
    // An edit taken back leaves the record without that photo.
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.0}})).unwrap();
    super::save(&mut app);
    assert_eq!(shoot.record(LIVE).len(), 2);
}

#[test]
fn cancel_and_done_remove_the_record() {
    let (shoot, mut app, ctx) = Shoot::new("acted", 2);
    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    super::save(&mut app);
    assert!(shoot.folder().join(LIVE).exists());
    assert_eq!(ui(&mut app, &ctx, json!({"cancel": true})).unwrap()["cancelled"], true);
    frames(&mut app, 2);
    assert!(!shoot.folder().join(LIVE).exists(), "Cancel discards the changes, the record with them");
    shoot.untouched();

    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    super::save(&mut app);
    assert!(shoot.folder().join(LIVE).exists());
    done(&mut app, &ctx).unwrap();
    assert!(!shoot.folder().join(LIVE).exists(), "Done saved the changes: nothing is left to offer");
    assert!(Path::new(&sidecar_path(&shoot.raws[0])).exists(), "Done wrote the sidecar");
    // The next start has nothing to ask.
    let (mut next, _) = shoot.start();
    super::offer(&mut next);
    assert!(!asked(&next) && next.raw_recovery.offered.is_empty());
}

#[test]
fn the_next_start_offers_the_changes_and_reopen_puts_them_back_unsaved() {
    let shoot = Shoot::crashed("reopen");
    let (mut app, ctx) = shoot.start();
    let trashed: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = trashed.clone();
    app.services.trash = Some(Box::new(move |path: &str| {
        log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        Ok(())
    }));
    super::offer(&mut app);
    assert!(asked(&app), "the start asks");
    assert_eq!(shoot.record(OFFERED).len(), 3, "the record waits for the answer");
    assert!(!shoot.folder().join(LIVE).exists());
    assert!(app.raw_shelf.is_empty() && app.session.documents().is_empty(), "nothing opens before the user answers");
    shoot.untouched();

    super::reopen(&mut app);
    assert_eq!(app.raw_shelf.len(), 3, "the photos open as File > Open opens them");
    assert_eq!(kept(&app, 0), Some(exposure(0.5)));
    assert_eq!(app.raw_shelf[1].raw.marks.rating, 4);
    assert!(app.raw_shelf[1].raw.marks.label.is_some());
    assert!(app.raw_shelf[2].raw.trash);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    frames(&mut app, 3);
    assert_eq!(shown(&app).exposure, 0.5, "the dialog shows the edit");
    let tiles = hosted(&app).unwrap().workspace().items().to_vec();
    assert!(tiles[1].rating == 4 && tiles[1].label.is_some() && tiles[2].delete && !tiles[0].delete, "the tiles show the marks");
    shoot.untouched();
    assert!(trashed.lock().unwrap().is_empty(), "no file moves until the user acts");

    // They are unsaved changes of this review now: its own record holds them, and the offered one is settled.
    super::save(&mut app);
    assert_eq!(shoot.record(LIVE).len(), 3);
    assert!(!shoot.folder().join(OFFERED).exists());

    // Done saves them as it saves any change.
    done(&mut app, &ctx).unwrap();
    let mut loaded = CameraRaw::default();
    xmp::load(&mut loaded, &std::fs::read(sidecar_path(&shoot.raws[0])).unwrap()).unwrap();
    assert_eq!(loaded.exposure, 0.5);
    let mut rated = CameraRaw::default();
    let report = xmp::load(&mut rated, &std::fs::read(sidecar_path(&shoot.raws[1])).unwrap()).unwrap();
    assert_eq!(report.marks.rating, 4);
    assert_eq!(trashed.lock().unwrap().iter().filter(|path| !path.ends_with(".xmp")).cloned().collect::<Vec<_>>(), vec![shoot.raws[2].clone()]);
    assert!(!shoot.folder().join(LIVE).exists());
}

#[test]
fn the_question_is_answered_through_the_dialog_host() {
    let shoot = Shoot::crashed("host");
    let (mut app, ctx) = shoot.start();
    frames(&mut app, 2);
    let id = crate::dialogs::alerts::prompt_tagged::<Offer>(&app).expect("the first frames ask");
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    frames(&mut app, 3);
    assert!(!asked(&app));
    assert_eq!(app.session.documents().len(), 3, "Reopen is the default answer and opens the photos");
    assert_eq!(shown(&app).exposure, 0.5);
    shoot.untouched();
}

#[test]
fn discard_removes_the_record_and_an_unanswered_question_keeps_it() {
    let shoot = Shoot::crashed("discard");
    // Not answered (or Not Now): the next start asks again.
    let (mut first, _) = shoot.start();
    super::offer(&mut first);
    assert!(asked(&first));
    drop(first);
    assert_eq!(shoot.record(OFFERED).len(), 3);

    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    assert!(asked(&app));
    super::discard(&mut app);
    assert!(!shoot.folder().join(OFFERED).exists() && app.raw_recovery.offered.is_empty());
    assert!(app.raw_shelf.is_empty() && app.session.documents().is_empty());
    shoot.untouched();

    // A photo opened afterwards is as its file and sidecar say.
    app.open_file(&shoot.raws[0], &shoot.dng).unwrap();
    assert!(kept(&app, 0).is_none() && !app.raw_shelf[0].raw.trash);
}

#[test]
fn opening_a_photo_without_choosing_reopen_gives_nothing_back() {
    let shoot = Shoot::crashed("not-chosen");
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    shoot.review(&mut app, &ctx);
    assert_eq!(shown(&app).exposure, 0.0);
    assert!(app.raw_shelf[1].raw.marks.is_empty() && !app.raw_shelf[2].raw.trash);
    assert_eq!(shoot.record(OFFERED).len(), 3, "the record stays");
}

#[test]
fn a_photo_or_sidecar_changed_since_gets_nothing_back_and_keeps_its_record() {
    let shoot = Shoot::crashed("changed");
    // The first photo was rewritten, and the second got a rating from elsewhere.
    set_modified(&shoot.raws[0], 1_000_000_777);
    std::fs::write(sidecar_path(&shoot.raws[1]), xmp::save_sidecar(&CameraRaw::default(), None, &Marks { rating: 2, label: None })).unwrap();
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert_eq!(app.raw_shelf.len(), 3);
    assert!(kept(&app, 0).is_none(), "a rewritten photo is not given the edit");
    assert_eq!(app.raw_shelf[1].raw.marks.rating, 2, "the rating saved since stays");
    assert!(app.raw_shelf[2].raw.trash, "the unchanged photo gets its mark back");
    let said = app.ui.notices.iter().filter(|notice| notice.title.contains("were not put back")).count();
    assert_eq!(said, 2, "each refusal is said: {:?}", app.ui.notices);
    // While the photos wait for the dialog, the offered record is whole; the dialog's own record then takes over
    // what was put back.
    super::save(&mut app);
    assert_eq!(shoot.record(OFFERED).len(), 3);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    super::save(&mut app);
    let offered: Vec<String> = shoot.record(OFFERED).into_iter().map(|photo| photo.path).collect();
    assert_eq!(offered, shoot.raws[..2].to_vec(), "what was not put back is still offered");
    assert_eq!(shoot.record(LIVE).into_iter().map(|photo| photo.path).collect::<Vec<_>>(), shoot.raws[2..].to_vec());
}

#[test]
fn an_edit_is_not_put_over_settings_saved_since() {
    let (shoot, mut app, ctx) = Shoot::new("settings-changed", 1);
    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    super::save(&mut app);
    drop(app);
    let mut elsewhere = CameraRaw::default();
    elsewhere.contrast = 30.0;
    std::fs::write(sidecar_path(&shoot.raws[0]), xmp::save_sidecar(&elsewhere, None, &Marks::default())).unwrap();
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert!(kept(&app, 0).is_none());
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert_eq!((shown(&app).exposure, shown(&app).contrast), (0.0, 30.0), "the dialog shows what was saved since");
}

/// A delete mark is not put back once the photo's saved settings are others, though nothing of its settings was edited.
#[test]
fn a_mark_is_not_put_back_over_settings_saved_since() {
    let shoot = Shoot::crashed("mark-settings-changed");
    let mut elsewhere = CameraRaw::default();
    elsewhere.contrast = 30.0;
    for path in &shoot.raws[1..] {
        std::fs::write(sidecar_path(path), xmp::save_sidecar(&elsewhere, None, &Marks::default())).unwrap();
    }
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert_eq!(kept(&app, 0), Some(exposure(0.5)), "the unchanged photo gets its edit back");
    assert_eq!(app.raw_shelf[1].raw.marks.rating, 0);
    assert!(!app.raw_shelf[2].raw.trash, "a photo developed since is not marked for deletion");
    assert_eq!(shoot.record(OFFERED).len(), 3, "the record stays");
}

/// Another photograph of the same length and time at the path gets nothing: a delete mark is the first one's.
#[test]
fn another_photo_with_the_same_length_and_time_gets_nothing_back() {
    let shoot = Shoot::crashed("same-length");
    let marked = shoot.raws[2].clone();
    let mut bytes = shoot.dng.clone();
    // The last byte is the mosaic's: a photograph that differs by one value.
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&marked, &bytes).unwrap();
    set_modified(&marked, 1_000_000_000);
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert_eq!(app.raw_shelf.len(), 3);
    assert!(!app.raw_shelf[2].raw.trash, "the other photograph is not marked for deletion");
    assert_eq!(app.raw_shelf[1].raw.marks.rating, 4, "an unchanged photo gets its marks back");
}

/// What a Done that kept the dialog open has saved is not an unsaved change, and a change made after it goes back over
/// what it saved.
#[test]
fn changes_a_done_saved_are_not_recorded_and_later_ones_start_from_them() {
    let (shoot, mut app, ctx) = Shoot::new("partly-saved", 1);
    // A photo beside it whose change can't be saved keeps the dialog open.
    let other = shoot.dir.join("photos").join("other.dng").to_string_lossy().into_owned();
    std::fs::write(&other, &shoot.dng).unwrap();
    app.open_file(&shoot.raws[0], &shoot.dng).unwrap();
    app.open_file(&other, &shoot.dng).unwrap();
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    ui(&mut app, &ctx, json!({"set": {"show": 1}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"show": 0}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    assert!(done(&mut app, &ctx).is_err());
    assert!(Path::new(&sidecar_path(&shoot.raws[0])).exists(), "it was saved");
    super::save(&mut app);
    let paths = |record: Vec<Photo>| record.into_iter().map(|photo| photo.path).collect::<Vec<_>>();
    assert_eq!(paths(shoot.record(LIVE)), std::slice::from_ref(&other), "only what is not saved is recorded");
    // Back to where it opened: a change to what is saved now.
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.0}})).unwrap();
    super::save(&mut app);
    assert_eq!(shoot.record(LIVE).len(), 2);
    drop(app);
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert_eq!(kept(&app, 0), Some(CameraRaw::default()), "{:?}", app.ui.notices);
}

#[test]
fn a_later_record_of_a_photo_replaces_the_offered_one() {
    let shoot = Shoot::crashed("merge");
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    // This run is not answered and crashes with another edit of the first photo.
    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}})).unwrap();
    super::save(&mut app);
    assert_eq!((shoot.record(OFFERED).len(), shoot.record(LIVE).len()), (3, 1));
    drop(app);
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    let offered = shoot.record(OFFERED);
    assert_eq!(offered.len(), 3);
    let first = offered.iter().find(|photo| photo.path == shoot.raws[0]).unwrap();
    assert_eq!(first.settings.as_ref().map(|edited| edited.to.exposure), Some(1.0));
    assert!(!shoot.folder().join(LIVE).exists());
}

/// The files of the private folder, in name order.
fn kept_files(shoot: &Shoot) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(shoot.folder()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    files.sort();
    files
}

/// The record `file` as JSON, changed by `change` and written back.
fn rewrite(shoot: &Shoot, file: &str, change: impl FnOnce(&mut Value)) {
    let path = shoot.folder().join(file);
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut record);
    std::fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
}

#[test]
fn an_unreadable_record_is_set_aside_under_another_name_and_recovery_goes_on() {
    let (shoot, mut app, ctx) = Shoot::new("unreadable", 1);
    std::fs::create_dir_all(shoot.folder()).unwrap();
    std::fs::write(shoot.folder().join(LIVE), b"{ not a record").unwrap();
    super::offer(&mut app);
    assert!(!asked(&app), "there is nothing to offer");
    let aside = shoot.folder().join("review.unreadable-1.json");
    assert_eq!(kept_files(&shoot), ["review.unreadable-1.json"], "the record has another name");
    assert_eq!(std::fs::read(&aside).unwrap(), b"{ not a record", "and is as it was");
    assert_eq!(app.ui.notices.len(), 1, "the user is told once: {:?}", app.ui.notices);
    assert!(app.ui.notices[0].title.contains(&*aside.to_string_lossy()), "the notice names the file: {}", app.ui.notices[0].title);
    assert!(!app.raw_recovery.blocked);

    // This run's review is recorded as any other.
    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    super::save(&mut app);
    assert_eq!(shoot.record(LIVE).len(), 1);
    assert_eq!(app.ui.notices.len(), 1, "nothing more is said");
    drop(app);

    // It crashes, and its record is damaged too: the earlier set-aside file is not written over, and the offered
    // record beside it is still offered.
    std::fs::rename(shoot.folder().join(LIVE), shoot.folder().join(OFFERED)).unwrap();
    std::fs::write(shoot.folder().join(LIVE), b"[1, 2").unwrap();
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    assert!(asked(&app) && app.raw_recovery.offered.len() == 1, "what can be read is offered");
    assert_eq!(kept_files(&shoot), [OFFERED, "review.unreadable-1.json", "review.unreadable-2.json"]);
    assert_eq!(std::fs::read(&aside).unwrap(), b"{ not a record");
    assert_eq!(std::fs::read(shoot.folder().join("review.unreadable-2.json")).unwrap(), b"[1, 2");
    drop(app);

    // An offered record that can't be read is set aside the same way, and a record of a version not known is one.
    std::fs::write(shoot.folder().join(OFFERED), br#"{"version": 99, "photos": []}"#).unwrap();
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    assert!(!asked(&app) && !app.raw_recovery.blocked);
    assert_eq!(kept_files(&shoot), ["offered.unreadable-1.json", "review.unreadable-1.json", "review.unreadable-2.json"]);
    assert_eq!(std::fs::read(shoot.folder().join("offered.unreadable-1.json")).unwrap(), br#"{"version": 99, "photos": []}"#);
    shoot.untouched();
}

#[test]
fn settings_of_a_record_pass_the_limits_a_sidecar_passes() {
    // Past a slider's range: put back at the limit, as the value of a sidecar is when it is loaded.
    let shoot = Shoot::crashed("limits");
    rewrite(&shoot, LIVE, |record| record["photos"][0]["settings"]["to"]["exposure"] = json!(99.0));
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    assert!(asked(&app));
    super::reopen(&mut app);
    assert_eq!(kept(&app, 0), Some(exposure(5.0)));
    let mut sidecar = CameraRaw::default();
    xmp::load(&mut sidecar, xmp::save(&exposure(99.0)).as_bytes()).unwrap();
    assert_eq!(kept(&app, 0), Some(sidecar), "a sidecar with that value loads as the same settings");
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert_eq!(shown(&app).exposure, 5.0);
    drop(app);

    // A curve no sidecar is given: the record can't be read. Nothing of it reaches the dialog, and it is set aside
    // whole. (A value that is no number is no JSON, and is refused with the file.)
    let shoot = Shoot::crashed("limits-curve");
    rewrite(&shoot, LIVE, |record| record["photos"][0]["settings"]["to"]["pointCurve"] = json!([[10.0, 10.0]]));
    let damaged = std::fs::read(shoot.folder().join(LIVE)).unwrap();
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    assert!(!asked(&app) && app.raw_recovery.offered.is_empty());
    assert_eq!(kept_files(&shoot), ["review.unreadable-1.json"]);
    assert_eq!(std::fs::read(shoot.folder().join("review.unreadable-1.json")).unwrap(), damaged);
    assert!(app.ui.notices.len() == 1 && app.ui.notices[0].title.contains("IMG_0000.nef"), "the notice says which photo's settings: {:?}", app.ui.notices);
    shoot.review(&mut app, &ctx);
    assert_eq!(shown(&app), CameraRaw::default());
    shoot.untouched();
}

#[test]
fn reopen_opens_the_photos_that_are_found_and_keeps_the_record_of_a_missing_one() {
    let shoot = Shoot::crashed("missing");
    // The second photo (four stars and a label) is on a card that is not in the reader.
    let away = shoot.dir.join("IMG_0001.away");
    std::fs::rename(&shoot.raws[1], &away).unwrap();
    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    assert!(asked(&app));
    super::reopen(&mut app);
    assert_eq!(app.raw_shelf.len(), 2, "the two photos that are there open");
    assert_eq!(kept(&app, 0), Some(exposure(0.5)));
    assert!(app.raw_shelf[1].raw.path.as_deref() == Some(shoot.raws[2].as_str()) && app.raw_shelf[1].raw.trash);
    let missing: Vec<_> = app.ui.notices.iter().filter(|notice| notice.title.contains("were not found")).collect();
    assert_eq!(missing.len(), 1, "one notice: {:?}", app.ui.notices);
    assert_eq!(missing[0].lines, vec![shoot.raws[1].clone()], "it names the photo");
    assert!(!Path::new(&shoot.raws[1]).exists() && !Path::new(&sidecar_path(&shoot.raws[1])).exists(), "nothing is made in its place");

    // The dialog's own record takes over the two; the missing photo's changes stay offered.
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    super::save(&mut app);
    assert_eq!(shoot.record(LIVE).len(), 2);
    let offered = shoot.record(OFFERED);
    assert_eq!(offered.iter().map(|photo| photo.path.as_str()).collect::<Vec<_>>(), [shoot.raws[1].as_str()]);
    assert!(offered[0].rating == 4 && offered[0].label.is_some());
    done(&mut app, &ctx).unwrap();
    assert_eq!(shoot.record(OFFERED).len(), 1, "Done saves the photos of the dialog, and leaves the other's record");
    drop(app);

    // The next start offers it again. With the photo still away, Reopen opens nothing and keeps the record.
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    assert!(asked(&app) && app.raw_recovery.offered.len() == 1);
    super::reopen(&mut app);
    assert!(app.raw_shelf.is_empty() && app.session.documents().is_empty());
    assert_eq!(shoot.record(OFFERED).len(), 1);
    drop(app);

    // Once it is back, it gets its rating and label.
    std::fs::rename(&away, &shoot.raws[1]).unwrap();
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert_eq!(app.raw_shelf.len(), 1);
    assert_eq!(app.raw_shelf[0].raw.marks.rating, 4);
    assert!(app.raw_shelf[0].raw.marks.label.is_some());
}

#[test]
fn a_control_request_is_not_asked_and_no_folder_keeps_nothing() {
    let shoot = Shoot::crashed("control");
    let (mut app, _) = shoot.start();
    app.automation_input = true;
    super::offer(&mut app);
    assert!(!asked(&app), "a control request is not asked");
    app.automation_input = false;
    super::offer(&mut app);
    assert!(asked(&app), "the user is");

    let (mut bare, bare_ctx) = shoot.start();
    bare.services.raw_review_recovery = None;
    shoot.review(&mut bare, &bare_ctx);
    ui(&mut bare, &bare_ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    super::save(&mut bare);
    super::offer(&mut bare);
    assert!(!asked(&bare) && !shoot.folder().join(LIVE).exists());
}

#[test]
fn a_pass_writes_the_record_at_most_once_a_second() {
    let (shoot, mut app, ctx) = Shoot::new("passes", 1);
    shoot.review(&mut app, &ctx);
    let a_while_ago = |app: &mut PhotocraftApp| app.raw_recovery.at = std::time::Instant::now().checked_sub(Duration::from_secs(2));
    let recorded = |shoot: &Shoot| shoot.record(LIVE).first().and_then(|photo| photo.settings.as_ref().map(|edited| edited.to.exposure));
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
    a_while_ago(&mut app);
    frames(&mut app, 1);
    assert_eq!(recorded(&shoot), Some(0.5), "the pass after an edit keeps it");
    // The record was just compared: the next edit waits for the second to be over.
    app.raw_recovery.at = Some(std::time::Instant::now());
    ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}})).unwrap();
    assert_eq!(recorded(&shoot), Some(0.5));
    a_while_ago(&mut app);
    frames(&mut app, 1);
    assert_eq!(recorded(&shoot), Some(1.0));
}

/// A rating, label or delete mark is put back only over the sidecar it was made over, with an edit beside it or not: the
/// whole record stays for the next start. An edit alone has the settings it was made from to go by.
#[test]
fn marks_with_an_edit_are_not_put_back_after_the_sidecar_changed() {
    let packet = |city: &str| {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" photoshop:City="{city}" crs:HasSettings="True" crs:Contrast2012="+10"/></rdf:RDF></x:xmpmeta>"#
        )
    };
    let cases = [
        ("rating", json!({"exposure": 0.5, "rating": 3})),
        ("label", json!({"exposure": 0.5, "label": "approved"})),
        ("delete", json!({"exposure": 0.5, "markedForDeletion": true})),
        ("edit", json!({"exposure": 0.5})),
    ];
    for (case, change) in cases {
        for changed in [false, true] {
            let (shoot, mut app, ctx) = Shoot::new(&format!("marks-edit-{case}-{changed}"), 1);
            std::fs::write(sidecar_path(&shoot.raws[0]), packet("Bonn")).unwrap();
            shoot.review(&mut app, &ctx);
            ui(&mut app, &ctx, json!({"set": change.clone()})).unwrap();
            super::save(&mut app);
            drop(app);
            if changed {
                std::fs::write(sidecar_path(&shoot.raws[0]), packet("Berlin")).unwrap();
            }
            let (mut app, _) = shoot.start();
            super::offer(&mut app);
            super::reopen(&mut app);
            let back = !changed || case == "edit";
            let held = &app.raw_shelf[0];
            assert_eq!(held.kept.as_ref().is_some_and(|(to, _)| to.exposure == 0.5), back, "{case}, changed: {changed}");
            let marked = held.raw.trash || held.raw.marks != held.raw.read_marks;
            assert_eq!(marked, back && case != "edit", "{case}, changed: {changed}");
            super::save(&mut app);
            assert_eq!(app.raw_recovery.applied.len(), usize::from(back), "{case}, changed: {changed}");
            assert_eq!(app.raw_recovery.offered.len(), 1, "{case}, changed: {changed}: the record stays until the changes are recorded again");
        }
    }
}

/// Presses Done, or Open, and lets what it starts finish.
fn press(app: &mut PhotocraftApp, ctx: &egui::Context, open: bool) {
    if !open {
        done(app, ctx).unwrap();
        return;
    }
    menu(app, ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap().unwrap();
    for _ in 0..3000 {
        crate::jobs_ui::tick(app, ctx);
        if app.raw_redevelop.is_empty() && !app.session.has_jobs() {
            frames(app, 3);
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the jobs never finished")
}

/// Puts a copy of the file at `path` in its place, with the same bytes and modification time, and keeps the file itself as
/// `away`: two files that only their identity tells apart.
fn swap_for_a_copy(path: &str, away: &Path) {
    let was = photocraft_io::OpenedFile::at(Path::new(path)).unwrap();
    std::fs::rename(path, away).unwrap();
    std::fs::write(path, std::fs::read(away).unwrap()).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(was.identity.modified).unwrap();
    let now = photocraft_io::OpenedFile::at(Path::new(path)).unwrap();
    assert_eq!((now.identity.len, now.identity.modified, now.content), (was.identity.len, was.identity.modified, was.content));
    assert_ne!(now.identity, was.identity, "it is another file");
}

/// A trash that only lists what it is asked to take.
fn listing_trash(app: &mut PhotocraftApp) -> Arc<Mutex<Vec<String>>> {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    app.services.trash = Some(Box::new(move |path: &str| {
        log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        Ok(())
    }));
    asked
}

/// The notices that say a delete mark was not put back.
fn unmarked(app: &PhotocraftApp) -> Vec<String> {
    app.ui.notices.iter().map(|notice| notice.title.clone()).filter(|title| title.contains("delete mark was not put back")).collect()
}

/// A review of three raws whose third has an edit, two stars and a delete mark, left open as a crash leaves it.
fn crashed_with_an_edited_mark(tag: &str) -> Shoot {
    let (shoot, mut app, ctx) = Shoot::new(tag, 3);
    shoot.review(&mut app, &ctx);
    shoot.edit(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"show": 2}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"exposure": 1.0}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"rating": 2}})).unwrap();
    super::save(&mut app);
    shoot
}

/// A copy with the same bytes and modification time in the marked file's place gets the edit and rating back, but not
/// the mark: neither Done nor Open moves it, shown in the filmstrip or hidden by its filter. The user is told.
fn check_mark_after_recovery(swapped: bool) {
    for (open, hidden) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("open: {open}, hidden: {hidden}, swapped: {swapped}");
        let shoot = crashed_with_an_edited_mark(&format!("copy-{open}-{hidden}-{swapped}"));
        let marked = shoot.raws[2].clone();
        if swapped {
            swap_for_a_copy(&marked, &shoot.dir.join("marked.away"));
        }
        let (mut app, ctx) = shoot.start();
        let trashed = listing_trash(&mut app);
        super::offer(&mut app);
        super::reopen(&mut app);
        assert_eq!(app.raw_shelf[2].raw.trash, !swapped, "{case}");
        assert_eq!(kept(&app, 2), Some(exposure(1.0)), "{case}: the edit is back");
        assert_eq!(app.raw_shelf[2].raw.marks.rating, 2, "{case}: and the rating");
        let said = unmarked(&app);
        assert_eq!(said.len(), usize::from(swapped), "{case}: {:?}", app.ui.notices);
        assert!(said.iter().all(|title| title.contains("IMG_0002.nef")), "{case}: {said:?}");

        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        frames(&mut app, 3);
        if hidden {
            ui(&mut app, &ctx, json!({"set": {"browse": {"filter": {"stars": 4}}}})).unwrap();
        }
        assert_eq!(hosted(&app).unwrap().workspace().items()[2].delete, !swapped, "{case}");
        press(&mut app, &ctx, open);
        let trashed = trashed.lock().unwrap().clone();
        if swapped {
            assert_eq!(trashed, Vec::<String>::new(), "{case}");
        } else {
            assert_eq!(trashed.first(), Some(&marked), "{case}: {:?}", app.ui.notices);
            assert!(trashed.iter().all(|path| *path == marked || *path == sidecar_path(&marked)), "{case}: {trashed:?}");
        }
        assert_eq!(std::fs::read(&marked).unwrap(), shoot.dng, "{case}");
    }
}

#[test]
fn a_delete_mark_is_not_put_back_on_a_copy_in_the_place_of_the_marked_file() {
    check_mark_after_recovery(true);
}

#[test]
fn a_delete_mark_is_put_back_on_the_marked_file_itself() {
    check_mark_after_recovery(false);
}

/// A record that doesn't say which file was marked (an earlier version's, or one of a volume that gives files no
/// identity) puts the edit back and not the mark. The user is told, and a mark alone stays on offer until they act.
#[test]
fn a_delete_mark_of_a_file_that_was_not_identified_is_not_put_back() {
    for removed in [true, false] {
        let (shoot, mut app, ctx) = Shoot::new(&format!("unidentified-{removed}"), 2);
        shoot.review(&mut app, &ctx);
        ui(&mut app, &ctx, json!({"set": {"exposure": 0.5}})).unwrap();
        ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
        ui(&mut app, &ctx, json!({"set": {"show": 1}})).unwrap();
        ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
        super::save(&mut app);
        drop(app);
        rewrite(&shoot, LIVE, |record| {
            for photo in record["photos"].as_array_mut().unwrap() {
                let photo = photo.as_object_mut().unwrap();
                if removed {
                    photo.remove("file_id");
                } else {
                    photo.insert("file_id".into(), Value::Null);
                }
            }
        });
        let (mut app, ctx) = shoot.start();
        let trashed = listing_trash(&mut app);
        super::offer(&mut app);
        assert!(asked(&app) && app.raw_recovery.offered.len() == 2, "the record is read");
        super::reopen(&mut app);
        assert_eq!(kept(&app, 0), Some(exposure(0.5)));
        assert!(app.raw_shelf.iter().all(|held| !held.raw.trash));
        assert_eq!(unmarked(&app).len(), 2, "{:?}", app.ui.notices);
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        super::save(&mut app);
        assert_eq!(shoot.record(LIVE).len(), 1, "the edit is this review's");
        let offered = shoot.record(OFFERED);
        assert!(offered.len() == 1 && offered[0].path == shoot.raws[1], "a mark alone is offered again after another crash");
        done(&mut app, &ctx).unwrap();
        assert!(trashed.lock().unwrap().is_empty());
        assert!(!shoot.folder().join(LIVE).exists() && !shoot.folder().join(OFFERED).exists(), "the user has acted on both");
        assert!(shoot.raws.iter().all(|path| std::fs::read(path).unwrap() == shoot.dng));
    }
}

/// The mark is the photo's, not its sidecar's: a sidecar another program saved again with the same content is no reason
/// to drop it.
#[test]
fn a_delete_mark_comes_back_beside_a_sidecar_replaced_by_the_same() {
    let (shoot, mut app, ctx) = Shoot::new("same-sidecar", 1);
    let sidecar = sidecar_path(&shoot.raws[0]);
    std::fs::write(&sidecar, xmp::save_sidecar(&exposure(0.5), None, &Marks::default())).unwrap();
    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
    super::save(&mut app);
    drop(app);
    swap_for_a_copy(&sidecar, &shoot.dir.join("sidecar.away"));
    let (mut app, _) = shoot.start();
    super::offer(&mut app);
    super::reopen(&mut app);
    assert!(app.raw_shelf[0].raw.trash && unmarked(&app).is_empty(), "{:?}", app.ui.notices);
}

/// A volume that doesn't number its files leaves them unidentified, in the record and at the next start.
#[cfg(windows)]
#[test]
fn a_file_without_a_number_is_not_identified() {
    let (shoot, _app, _ctx) = Shoot::new("no-number", 1);
    let file = photocraft_io::FileIdentity::of_path(Path::new(&shoot.raws[0])).unwrap();
    assert!(super::FileId::of(&file).is_some());
    assert_eq!(super::FileId::of(&photocraft_io::FileIdentity { windows_file_id: None, ..file }), None);
}

/// What is at a photo's path after the photo itself was moved away.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    /// Another photograph, of the same length and modification time.
    Other,
    /// A file with the same bytes and modification time.
    Copy,
}

/// Exposure +0.75 and a delete mark on the first of two raws and three stars on the second are interrupted and not
/// answered. The first raw is then moved to the returned path, `next` takes its place, gets four stars, and that review
/// is interrupted too.
fn interrupted_twice_at_one_path(tag: &str, next: Next) -> (Shoot, PathBuf) {
    let (shoot, mut app, ctx) = Shoot::new(tag, 2);
    shoot.review(&mut app, &ctx);
    ui(&mut app, &ctx, json!({"set": {"exposure": 0.75}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"markedForDeletion": true}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"show": 1}})).unwrap();
    ui(&mut app, &ctx, json!({"set": {"rating": 3}})).unwrap();
    super::save(&mut app);
    drop(app);

    let (mut app, ctx) = shoot.start();
    super::offer(&mut app);
    let away = shoot.dir.join("first.away");
    swap_for_a_copy(&shoot.raws[0], &away);
    if next == Next::Other {
        let mut bytes = shoot.dng.clone();
        // The last byte is the mosaic's: a photograph that differs by one value.
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&shoot.raws[0], &bytes).unwrap();
        set_modified(&shoot.raws[0], 1_000_000_000);
    }
    assert_eq!(app.open_paths(&shoot.raws[..1]), 1);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    assert!(shown(&app).exposure == 0.0 && !app.raw.as_ref().unwrap().raw_open.as_ref().unwrap().trash);
    ui(&mut app, &ctx, json!({"set": {"rating": 4}})).unwrap();
    super::save(&mut app);
    assert_eq!((shoot.record(OFFERED).len(), shoot.record(LIVE).len()), (2, 1));
    (shoot, away)
}

/// The photos of a record as (path, exposure of an edit, rating, delete mark), in order.
fn told(photos: &[Photo]) -> Vec<(String, Option<f32>, u8, bool)> {
    let mut told: Vec<_> =
        photos.iter().map(|photo| (photo.path.clone(), photo.settings.as_ref().map(|edited| edited.to.exposure), photo.rating, photo.delete)).collect();
    told.sort_by(|a, b| (&a.0, a.2).cmp(&(&b.0, b.2)));
    told
}

/// Another photograph recorded at the path of one that waits for its answer takes nothing from it: both records are
/// offered, each goes back only to its own file, and the first is still there after the second is settled.
#[test]
fn a_photo_that_took_the_path_of_an_offered_one_leaves_its_record() {
    for next in [Next::Other, Next::Copy] {
        let (shoot, away) = interrupted_twice_at_one_path(&format!("path-{next:?}"), next);
        let (path, other) = (shoot.raws[0].clone(), shoot.raws[1].clone());
        let first = (path.clone(), Some(0.75), 0, true);
        let all = vec![first.clone(), (path.clone(), None, 4, false), (other, None, 3, false)];
        let live = std::fs::read(shoot.folder().join(LIVE)).unwrap();
        let (mut app, _) = shoot.start();
        super::offer(&mut app);
        assert_eq!(told(&app.raw_recovery.offered), all, "{next:?}: both records of the path wait");
        assert_eq!(told(&shoot.record(OFFERED)), all, "{next:?}");
        drop(app);
        // A start cut off after the offered record was written and before the review's was removed takes it in again.
        std::fs::write(shoot.folder().join(LIVE), live).unwrap();
        let (mut app, ctx) = shoot.start();
        let trashed = listing_trash(&mut app);
        super::offer(&mut app);
        assert_eq!(told(&shoot.record(OFFERED)), all, "{next:?}: nothing is lost or doubled");
        assert!(!shoot.folder().join(LIVE).exists());

        super::reopen(&mut app);
        assert_eq!(app.session.documents().len(), 2, "{next:?}: the file at the path opens once");
        assert_eq!(app.raw_shelf[0].raw.marks.rating, 4, "{next:?}: it gets its own rating");
        assert!(kept(&app, 0).is_none() && !app.raw_shelf[0].raw.trash, "{next:?}: and nothing of the first photo's");
        assert_eq!(app.raw_shelf[1].raw.marks.rating, 3, "{next:?}");
        let said = app.ui.notices.iter().filter(|notice| notice.title.contains("IMG_0000.nef")).count();
        assert_eq!(said, 1, "{next:?}: the user is told of the other record: {:?}", app.ui.notices);
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        super::save(&mut app);
        assert_eq!(told(&shoot.record(OFFERED)), std::slice::from_ref(&first), "{next:?}: only what was put back is settled");
        // Cancel leaves the file at the path as the first photo's changes would find it.
        ui(&mut app, &ctx, json!({"cancel": true})).unwrap();
        frames(&mut app, 2);
        drop(app);

        let (mut app, _) = shoot.start();
        super::offer(&mut app);
        assert!(asked(&app), "{next:?}: the first photo's changes are offered again");
        super::reopen(&mut app);
        assert!(kept(&app, 0).is_none() && !app.raw_shelf[0].raw.trash && app.raw_shelf[0].raw.marks.is_empty(), "{next:?}");
        super::save(&mut app);
        assert_eq!(told(&shoot.record(OFFERED)), [first], "{next:?}");
        drop(app);

        // Back at its path, the first photo gets its changes. On Unix a renamed file is not known by its identity.
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&away, &path).unwrap();
        let (mut app, _) = shoot.start();
        super::offer(&mut app);
        super::reopen(&mut app);
        let known = cfg!(windows);
        assert_eq!(kept(&app, 0).is_some(), known || next == Next::Other, "{next:?}: {:?}", app.ui.notices);
        assert_eq!(app.raw_shelf[0].raw.trash, known, "{next:?}");
        assert!(trashed.lock().unwrap().is_empty());
    }
}

/// With both records of a path waiting, the first photo put back there gets its own, not the later one.
#[cfg(windows)]
#[test]
fn a_photo_put_back_at_its_path_gets_its_own_record_of_the_two() {
    for next in [Next::Other, Next::Copy] {
        let (shoot, away) = interrupted_twice_at_one_path(&format!("put-back-{next:?}"), next);
        let path = shoot.raws[0].clone();
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&away, &path).unwrap();
        for run in 0..2 {
            let (mut app, ctx) = shoot.start();
            super::offer(&mut app);
            super::reopen(&mut app);
            assert_eq!(app.raw_shelf[0].raw.marks.rating, 0, "{next:?}, {run}: the later photo's rating stays with it");
            assert_eq!((kept(&app, 0).is_some(), app.raw_shelf[0].raw.trash), (run == 0, run == 0), "{next:?}, {run}");
            filmstrip::open_held(&mut app, &ctx, 0).unwrap();
            super::save(&mut app);
            ui(&mut app, &ctx, json!({"cancel": true})).unwrap();
            frames(&mut app, 2);
            assert!(told(&shoot.record(OFFERED)).contains(&(path.clone(), None, 4, false)), "{next:?}, {run}: and waits for it");
        }
    }
}

/// The same content at the same path is not known to be the same photo when a record doesn't say which file it was
/// (an earlier version's): both stay, the later one is put back, and a second start takes in nothing twice.
#[test]
fn records_that_do_not_identify_their_file_do_not_replace_each_other() {
    for (first_named, later_named) in [(false, true), (true, false), (false, false)] {
        let case = format!("first named: {first_named}, later: {later_named}");
        let (shoot, _away) = interrupted_twice_at_one_path(&format!("unnamed-{first_named}-{later_named}"), Next::Copy);
        for (file, named) in [(OFFERED, first_named), (LIVE, later_named)] {
            if !named {
                rewrite(&shoot, file, |record| {
                    record["photos"][0].as_object_mut().unwrap().remove("file_id");
                });
            }
        }
        let live = std::fs::read(shoot.folder().join(LIVE)).unwrap();
        for _ in 0..2 {
            let (mut app, _) = shoot.start();
            super::offer(&mut app);
            assert_eq!(app.raw_recovery.offered.len(), 3, "{case}");
            drop(app);
            std::fs::write(shoot.folder().join(LIVE), &live).unwrap();
        }
        let (mut app, _) = shoot.start();
        super::offer(&mut app);
        super::reopen(&mut app);
        assert_eq!(app.raw_shelf[0].raw.marks.rating, 4, "{case}");
        assert!(kept(&app, 0).is_none() && !app.raw_shelf[0].raw.trash, "{case}");
    }
}

/// A record that can't be written is said once, until one has been written again: the next failure is said too.
#[test]
fn each_time_the_record_stops_being_kept_is_said_once() {
    let (shoot, mut app, ctx) = Shoot::new("write-fails", 1);
    shoot.review(&mut app, &ctx);
    super::save(&mut app);
    let live = shoot.folder().join(LIVE);
    let save = |app: &mut PhotocraftApp, exposure: f32| {
        ui(app, &ctx, json!({"set": {"exposure": exposure}})).unwrap();
        super::save(app);
        app.ui.notices.iter().filter(|notice| notice.title.contains("could not be kept for the next start")).count()
    };
    // A folder with the record's name is in its way.
    std::fs::create_dir_all(&live).unwrap();
    assert_eq!((save(&mut app, 0.5), save(&mut app, 0.6), save(&mut app, 0.7)), (1, 1, 1), "one failure is said once: {:?}", app.ui.notices);
    std::fs::remove_dir(&live).unwrap();
    assert_eq!(save(&mut app, 0.8), 1);
    assert_eq!(shoot.record(LIVE).len(), 1, "the record is kept again");

    std::fs::remove_file(&live).unwrap();
    std::fs::create_dir(&live).unwrap();
    assert_eq!((save(&mut app, 0.9), save(&mut app, 1.0)), (2, 2), "the second failure is said, once");
    // Taking the edit back removes the record. That keeps nothing, so the failure is not over.
    std::fs::remove_dir(&live).unwrap();
    assert_eq!(save(&mut app, 0.0), 2);
    std::fs::create_dir(&live).unwrap();
    assert_eq!(save(&mut app, 1.1), 2);
}
