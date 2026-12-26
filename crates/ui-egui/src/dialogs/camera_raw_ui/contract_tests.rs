//! The Camera Raw completion contract (Done, Open, Cancel), driven through the real dialog: 500 raws on disk, 20
//! edited, 3 selected. Each clause is asserted as the contract words it, whatever the code does today: a test reports
//! every clause it finds broken, not only the first.
//!
//! The files are tiny synthetic DNG data. They are named `.nef` where a sidecar is expected, because a `.dng` never
//! gets one here.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use photocraft_io::camera_raw_xmp::{self as xmp, Marks};
use serde_json::{Value, json};

use super::sync_tests::{kept, shown, ui};
use super::tests::{open_read, raw_app};
use super::{CameraRaw, PhotocraftApp, filmstrip, menu, sidecar_path};

const PHOTOS: usize = 500;
const EDITED: usize = 20;
/// The places selected beside the shown raw (place 0) before Open: three edited raws, one with a sidecar already.
const SELECTED_BESIDE: [usize; 2] = [1, 10];
const CONTRAST: f32 = 25.0;

/// What lies beside a raw before the dialog opens.
#[derive(Clone, Copy, PartialEq)]
enum Seed {
    Nothing,
    /// A sidecar PhotoCraft wrote earlier: exposure +0.5.
    Ours,
    /// The same with a property PhotoCraft has no setting for.
    OursWithExtra,
    /// Another application's sidecar: exposure +0.5, a rating and a keyword.
    Foreign,
}

const FOREIGN: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmp:Rating="3" crs:Exposure2012="+0.50">
   <dc:subject><rdf:Bag><rdf:li>keep-me</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;

/// A file's bytes and modification time; `None` while there is no file.
type Stamp = Option<(Vec<u8>, SystemTime)>;

fn stamp(path: &str) -> Stamp {
    let bytes = std::fs::read(path).ok()?;
    Some((bytes, std::fs::metadata(path).unwrap().modified().unwrap()))
}

/// Puts `path`'s modification time well in the past, so a rewrite of the same bytes shows.
fn age(path: &str) {
    std::fs::File::options().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
}

/// The broken clauses a test found, with the raws each one failed for.
#[derive(Default)]
struct Clauses(BTreeMap<&'static str, Vec<String>>);

impl Clauses {
    fn check(&mut self, holds: bool, clause: &'static str, detail: impl std::fmt::Display) {
        if !holds {
            self.0.entry(clause).or_default().push(detail.to_string());
        }
    }

    fn finish(self) {
        let report: Vec<String> = self
            .0
            .iter()
            .map(|(clause, found)| format!("- {clause}: {} failure(s), first: {}", found.len(), found.iter().take(5).cloned().collect::<Vec<_>>().join("; ")))
            .collect();
        assert!(report.is_empty(), "contract clauses broken:\n{}", report.join("\n"));
    }
}

/// Raws in a folder of their own, all open in the dialog with the first one shown.
struct Shoot {
    app: Box<PhotocraftApp>,
    ctx: egui::Context,
    dir: PathBuf,
    raws: Vec<String>,
    dng: Vec<u8>,
    raws_before: Vec<Stamp>,
    sidecars_before: Vec<Stamp>,
    /// The paths the app asked to write, in order.
    writes: Arc<Mutex<Vec<String>>>,
}

impl Drop for Shoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Shoot {
    fn new(tag: &str, extension: &str, seeds: &[Seed]) -> Self {
        let (mut app, dng) = raw_app();
        let ctx = app.ctx().clone();
        let dir = std::env::temp_dir().join(format!("photocraft-contract-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The desktop app's writer (`apps/photocraft/src/services.rs`), with the paths recorded.
        let writes: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = writes.clone();
        app.services.write_new = Some(Box::new(move |path: &str, bytes: &[u8]| {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
            photocraft_format::atomic_write(std::path::Path::new(path), bytes).map_err(|e| e.to_string())
        }));
        let earlier = cr!(exposure: 0.5);
        let ours = xmp::save_sidecar(&earlier, None, &Marks::default());
        let extra = ours.replacen("<rdf:Description", "<rdf:Description xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" exif:UserComment=\"keep-me\"", 1);
        assert!(extra.contains("keep-me") && xmp::is_photocraft_xmp(extra.as_bytes()), "the extra property is in our sidecar");
        let mut raws = Vec::new();
        for (i, seed) in seeds.iter().enumerate() {
            let path = dir.join(format!("IMG_{i:04}.{extension}")).to_string_lossy().into_owned();
            std::fs::write(&path, &dng).unwrap();
            age(&path);
            let sidecar = match seed {
                Seed::Nothing => None,
                Seed::Ours => Some(ours.as_str()),
                Seed::OursWithExtra => Some(extra.as_str()),
                Seed::Foreign => Some(FOREIGN),
            };
            if let Some(text) = sidecar {
                std::fs::write(sidecar_path(&path), text).unwrap();
                age(&sidecar_path(&path));
            }
            raws.push(path);
        }
        let raws_before = raws.iter().map(|p| stamp(p)).collect();
        let sidecars_before = raws.iter().map(|p| stamp(&sidecar_path(p))).collect();
        for path in &raws {
            open_read(&mut app, path, &dng);
        }
        assert_eq!(app.raw_shelf.len(), seeds.len(), "every raw waits in the filmstrip");
        assert_eq!(app.session.documents().len(), seeds.len());
        filmstrip::open_held(&mut app, &ctx, 0).unwrap();
        Shoot { app, ctx, dir, raws, dng, raws_before, sidecars_before, writes }
    }

    /// The 500-raw shoot: 0..10 edited with no sidecar, 10..20 edited with ours, 20..40 untouched with ours, 40..45
    /// untouched with another application's, the rest untouched with none. Twenty are edited in one synced step.
    fn large(tag: &str) -> Self {
        let seeds: Vec<Seed> = (0..PHOTOS)
            .map(|i| match i {
                10..40 => Seed::Ours,
                40..45 => Seed::Foreign,
                _ => Seed::Nothing,
            })
            .collect();
        let mut shoot = Self::new(tag, "nef", &seeds);
        let reply = shoot.ui(json!({"set": {"select": (1..EDITED).collect::<Vec<_>>()}}));
        assert_eq!(reply["filmstrip"]["items"].as_array().map(Vec::len), Some(PHOTOS), "the dialog holds every raw");
        assert_eq!(reply["filmstrip"]["selected"].as_array().map(Vec::len), Some(EDITED), "the edit reaches {EDITED} raws");
        shoot.ui(json!({"set": {"contrast": CONTRAST}}));
        assert_eq!(shown(&shoot.app).contrast, CONTRAST);
        for i in 1..EDITED {
            assert_eq!(kept(&shoot.app, i).map(|s| s.contrast), Some(CONTRAST), "raw {i} is edited");
        }
        shoot.ui(json!({"set": {"select": SELECTED_BESIDE}}));
        shoot
    }

    fn ui(&mut self, request: Value) -> Value {
        ui(&mut self.app, &self.ctx, request).unwrap()
    }

    /// Done: the reply lands on a later frame.
    fn done(&mut self) -> Result<Value, String> {
        menu(&mut self.app, &self.ctx, "filter.cameraRaw", &json!({"ui": {"done": true}})).unwrap()?;
        for _ in 0..50 {
            crate::canvas::testing::frame(&mut self.app);
            if let Some(reply) = self.app.raw_reply.take() {
                for _ in 0..3 {
                    crate::canvas::testing::frame(&mut self.app);
                }
                return reply;
            }
        }
        panic!("Done was never answered")
    }

    /// The files the app created, and the sidecars it edited in place.
    fn written(&self) -> BTreeSet<String> {
        let mut written: BTreeSet<String> = self.writes.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect();
        for (path, before) in self.raws.iter().map(|raw| sidecar_path(raw)).zip(&self.sidecars_before) {
            if before.is_some() && stamp(&path) != *before {
                written.insert(path);
            }
        }
        written
    }

    fn sidecars(&self, places: impl IntoIterator<Item = usize>) -> BTreeSet<String> {
        places.into_iter().map(|i| sidecar_path(&self.raws[i])).collect()
    }

    fn settings_on_disk(&self, i: usize) -> Option<CameraRaw> {
        let bytes = std::fs::read(sidecar_path(&self.raws[i])).ok()?;
        let mut settings = CameraRaw::default();
        xmp::load(&mut settings, &bytes).ok()?;
        Some(settings)
    }

    fn closed(&self, c: &mut Clauses, clause: &'static str) {
        c.check(self.app.raw.is_none() && super::hosted(&self.app).is_none(), clause, "the dialog is still open");
        c.check(self.app.raw_shelf.is_empty(), clause, format!("{} raws still held", self.app.raw_shelf.len()));
    }

    /// Clauses every completion keeps: raws byte for byte and at their times, the listed sidecars likewise, and no
    /// file beyond the raws and their one sidecar each.
    fn integrity(&self, c: &mut Clauses, unchanged: impl IntoIterator<Item = usize>) {
        for (i, path) in self.raws.iter().enumerate() {
            c.check(stamp(path) == self.raws_before[i], "raw image data and modification time never change", i);
        }
        for i in unchanged {
            let now = stamp(&sidecar_path(&self.raws[i]));
            let before = &self.sidecars_before[i];
            c.check(now.as_ref().map(|s| &s.0) == before.as_ref().map(|s| &s.0), "unchanged sidecars keep their bytes", i);
            c.check(now.map(|s| s.1) == before.as_ref().map(|s| s.1), "unchanged sidecars keep their modification time", i);
        }
        let allowed: BTreeSet<String> = self.raws.iter().flat_map(|p| [p.clone(), sidecar_path(p)]).collect();
        for entry in std::fs::read_dir(&self.dir).unwrap() {
            let path = entry.unwrap().path().to_string_lossy().into_owned();
            c.check(allowed.contains(&path), "no duplicate or leftover permanent files", &path);
        }
    }

    /// The twenty changed sidecars are written, and nothing else is.
    fn changed_adjustments_saved(&self, c: &mut Clauses) {
        for i in 0..EDITED {
            let saved = self.settings_on_disk(i);
            c.check(saved.as_ref().is_some_and(|s| s.contrast == CONTRAST), "all changed adjustments in the session are saved", i);
            if i >= 10 {
                c.check(saved.is_some_and(|s| s.exposure == 0.5), "an updated sidecar keeps the settings it had", i);
            }
        }
        let expected = self.sidecars(0..EDITED);
        let written = self.written();
        for path in written.difference(&expected) {
            c.check(false, "unchanged sidecars are not rewritten", path);
        }
        for i in (0..PHOTOS).filter(|i| *i >= EDITED && self.sidecars_before[*i].is_none()) {
            c.check(stamp(&sidecar_path(&self.raws[i])).is_none(), "a sidecar is created only when adjustments need saving", i);
        }
    }
}

/// Some pixels of the document opened from `path`.
fn pixels(app: &PhotocraftApp, path: &str) -> Vec<[f32; 4]> {
    let Some(st) = app.session.documents().iter().find(|st| st.path.as_deref() == Some(path)) else { return Vec::new() };
    let Some(surface) = st.doc.layers.iter().find_map(|l| l.surface()) else { return Vec::new() };
    (0..8).map(|i| surface.rgba(4 + i * 5, 4 + i * 3)).collect()
}

#[test]
fn done_saves_every_changed_adjustment_of_500_and_opens_nothing() {
    let mut shoot = Shoot::large("done");
    let reply = shoot.done();
    let mut c = Clauses::default();
    c.check(reply.as_ref().is_ok_and(|r| r["done"] == true), "Done completes", format!("{reply:?}"));
    shoot.changed_adjustments_saved(&mut c);
    c.check(shoot.app.session.documents().is_empty(), "Done opens no editor documents", shoot.app.session.documents().len());
    shoot.closed(&mut c, "Done closes Camera Raw");
    shoot.integrity(&mut c, EDITED..PHOTOS);
    c.finish();
}

#[test]
fn open_saves_every_changed_adjustment_of_500_and_opens_exactly_the_3_selected() {
    let mut shoot = Shoot::large("open");
    let chosen: Vec<String> = std::iter::once(0).chain(SELECTED_BESIDE).map(|i| shoot.raws[i].clone()).collect();
    let unadjusted: Vec<_> = chosen.iter().map(|p| pixels(&shoot.app, p)).collect();
    let reply = ui(&mut shoot.app, &shoot.ctx, json!({"commit": true}));
    let mut c = Clauses::default();
    c.check(reply.as_ref().is_ok_and(|r| r["opened"].as_array().is_some_and(|o| o.len() == 3)), "Open completes with three", format!("{reply:?}"));
    shoot.changed_adjustments_saved(&mut c);
    // Existing sidecars are edited in place; only the ten raws without one reach the writer.
    let writes = shoot.writes.lock().unwrap_or_else(PoisonError::into_inner).len();
    c.check(writes == 10, "each new sidecar is written once", writes);
    let open: BTreeSet<String> = shoot.app.session.documents().iter().filter_map(|st| st.path.clone()).collect();
    c.check(shoot.app.session.documents().len() == 3, "Open opens exactly the selected photographs", shoot.app.session.documents().len());
    c.check(open == chosen.iter().cloned().collect(), "Open opens exactly the selected photographs", format!("{open:?}"));
    for (path, before) in chosen.iter().zip(&unadjusted) {
        let after = pixels(&shoot.app, path);
        c.check(!after.is_empty() && &after != before, "opened photographs have their adjustments applied", path);
    }
    shoot.closed(&mut c, "Open closes Camera Raw");
    shoot.integrity(&mut c, EDITED..PHOTOS);
    c.finish();
}

#[test]
fn cancel_of_500_publishes_nothing_and_opens_nothing() {
    let mut shoot = Shoot::large("cancel");
    let reply = ui(&mut shoot.app, &shoot.ctx, json!({"cancel": true}));
    let mut c = Clauses::default();
    c.check(reply.as_ref().is_ok_and(|r| r["cancelled"] == true), "Cancel completes", format!("{reply:?}"));
    for path in shoot.written() {
        c.check(false, "Cancel publishes no XMP writes", path);
    }
    c.check(shoot.app.session.documents().is_empty(), "Cancel opens no editor documents", shoot.app.session.documents().len());
    shoot.closed(&mut c, "Cancel closes Camera Raw");
    // Every sidecar, the edited raws' included: those on disk stand for earlier committed saves.
    shoot.integrity(&mut c, 0..PHOTOS);
    c.finish();
}

#[test]
fn done_with_undone_edits_unchanged_and_foreign_sidecars() {
    let seeds = [Seed::Nothing, Seed::Ours, Seed::Ours, Seed::Foreign, Seed::Foreign, Seed::Nothing, Seed::OursWithExtra];
    let mut shoot = Shoot::new("mixed", "nef", &seeds);
    // 0 and 1: edited, then undone.
    for i in [0, 1] {
        if i != 0 {
            shoot.ui(json!({"set": {"show": i}}));
        }
        let start = shown(&shoot.app);
        shoot.ui(json!({"set": {"contrast": CONTRAST}}));
        shoot.ui(json!({"undo": true}));
        assert_eq!(shown(&shoot.app), start, "the undo takes raw {i} back");
    }
    // 4, 5 and 6: edited.
    for i in [4, 5, 6] {
        shoot.ui(json!({"set": {"show": i}}));
        shoot.ui(json!({"set": {"contrast": CONTRAST}}));
        assert_eq!(shown(&shoot.app).contrast, CONTRAST);
    }
    let reply = shoot.done();
    let mut c = Clauses::default();
    c.check(reply.as_ref().is_ok_and(|r| r["done"] == true), "Done completes", format!("{reply:?}"));
    for i in [4, 5, 6] {
        c.check(shoot.settings_on_disk(i).is_some_and(|s| s.contrast == CONTRAST), "all changed adjustments in the session are saved", i);
    }
    let text = |i: usize| std::fs::read_to_string(sidecar_path(&shoot.raws[i])).unwrap_or_default();
    c.check(text(4).contains("keep-me") && text(4).contains("Rating"), "an updated sidecar keeps unrelated metadata", "another application's");
    c.check(text(6).contains("keep-me"), "an updated sidecar keeps unrelated metadata", "PhotoCraft's with an extra property");
    for path in shoot.written().difference(&shoot.sidecars([4, 5, 6])) {
        c.check(false, "unchanged sidecars are not rewritten", path);
    }
    c.check(shoot.settings_on_disk(0).is_none(), "a sidecar is created only when adjustments need saving", "edit then undo");
    c.check(shoot.app.session.documents().is_empty(), "Done opens no editor documents", shoot.app.session.documents().len());
    shoot.closed(&mut c, "Done closes Camera Raw");
    shoot.integrity(&mut c, [0, 1, 2, 3]);
    c.finish();
}

/// A `.dng` gets no sidecar here and is not modified, so Done and Open of changed adjustments are refused with the
/// adjustments still shown, and Cancel writes nothing.
#[test]
fn changed_adjustments_of_unselected_dng_files_refuse_done_and_cancel_writes_nothing() {
    let mut shoot = Shoot::new("dng", "dng", &[Seed::Nothing; 3]);
    shoot.ui(json!({"set": {"selectAll": true}}));
    shoot.ui(json!({"set": {"contrast": CONTRAST}}));
    let reply = shoot.done();
    assert!(reply.is_err() && shoot.app.raw.is_some(), "{reply:?}");
    shoot.ui(json!({"set": {"select": []}}));
    let reply = open_now(&mut shoot);
    assert!(reply.is_err() && shoot.app.raw.is_some(), "{reply:?}");
    assert_eq!(shown(&shoot.app).contrast, CONTRAST);
    for i in 1..3 {
        assert_eq!(kept(&shoot.app, i).map(|s| s.contrast), Some(CONTRAST), "raw {i}");
    }
    shoot.ui(json!({"cancel": true}));
    assert!(shoot.app.raw.is_none() && shoot.written().is_empty());
    for (i, path) in shoot.raws.iter().enumerate() {
        assert_eq!(stamp(path), shoot.raws_before[i], "raw {i} is not modified");
        assert!(!std::path::Path::new(&sidecar_path(path)).exists(), "raw {i}");
    }
}

/// A shoot of three edited raws whose sidecars can't be written; each refused write is still recorded.
fn unwritable(tag: &str) -> Shoot {
    let mut shoot = Shoot::new(tag, "nef", &[Seed::Nothing; 3]);
    let log = shoot.writes.clone();
    shoot.app.services.write_new = Some(Box::new(move |path: &str, _: &[u8]| {
        log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        Err("the disk is full".to_string())
    }));
    shoot.ui(json!({"set": {"selectAll": true}}));
    shoot.ui(json!({"set": {"contrast": CONTRAST}}));
    shoot
}

/// A failed save keeps the adjustments for a retry and is not reported as success.
fn kept_for_retry(shoot: &Shoot, reply: &Result<Value, String>) {
    let mut c = Clauses::default();
    // Without an attempted write the failure under test never happened.
    c.check(!shoot.written().is_empty(), "a required write is attempted", "no sidecar write was asked for");
    let succeeded = reply.as_ref().is_ok_and(|r| r["done"] != false);
    c.check(!succeeded, "success is never reported while required writes are unresolved", format!("{reply:?}"));
    c.check(shoot.app.raw.is_some(), "a failed save preserves the adjustments for retry", "the dialog closed");
    if shoot.app.raw.is_some() {
        c.check(shown(&shoot.app).contrast == CONTRAST, "a failed save preserves the adjustments for retry", "the shown raw lost its edit");
        for i in 1..3 {
            c.check(kept(&shoot.app, i).is_some_and(|s| s.contrast == CONTRAST), "a failed save preserves the adjustments for retry", i);
        }
    }
    shoot.integrity(&mut c, 0..3);
    c.finish();
}

#[test]
fn done_with_a_failed_save_keeps_the_adjustments() {
    let mut shoot = unwritable("done-unwritable");
    let reply = shoot.done();
    kept_for_retry(&shoot, &reply);
}

#[test]
fn open_with_a_failed_save_keeps_the_adjustments() {
    let mut shoot = unwritable("open-unwritable");
    let reply = ui(&mut shoot.app, &shoot.ctx, json!({"commit": true}));
    kept_for_retry(&shoot, &reply);
}

/// Three edited raws: 0 (shown) and 1 are selected, 2 is not; 0 and 2 are marked for deletion. Returns the shoot and
/// the paths asked of the trash.
fn marked_shoot(tag: &str) -> (Shoot, Arc<Mutex<Vec<String>>>) {
    let mut shoot = Shoot::new(tag, "nef", &[Seed::Nothing; 3]);
    let trashed: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = trashed.clone();
    // The photos asked of the trash. The sidecar that goes with one has tests of its own.
    shoot.app.services.trash = Some(Box::new(move |path: &str| {
        if !path.ends_with(".xmp") {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        }
        Ok(())
    }));
    shoot.ui(json!({"set": {"selectAll": true}}));
    shoot.ui(json!({"set": {"exposure": 0.5}}));
    for i in [2, 0] {
        shoot.ui(json!({"set": {"show": i}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
    }
    shoot.ui(json!({"set": {"select": [1]}}));
    (shoot, trashed)
}

/// Open as the button does it, with no frame after it: background develops have not landed yet.
fn open_now(shoot: &mut Shoot) -> Result<Value, String> {
    menu(&mut shoot.app, &shoot.ctx, "filter.cameraRaw", &json!({"ui": {"commit": true}})).unwrap()
}

fn land(shoot: &mut Shoot) {
    for _ in 0..3000 {
        crate::jobs_ui::tick(&mut shoot.app, &shoot.ctx);
        if shoot.app.raw_redevelop.is_empty() && !shoot.app.session.has_jobs() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the jobs never finished")
}

fn calls(log: &Arc<Mutex<Vec<String>>>) -> BTreeSet<String> {
    log.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
}

#[test]
fn open_with_a_failed_save_on_an_unselected_raw_opens_and_moves_nothing() {
    let (mut shoot, trashed) = marked_shoot("unselected-unwritable");
    // Raw 1 is the one left out, so its failed save is the only thing in the way.
    shoot.ui(json!({"set": {"select": [2]}}));
    let refused = sidecar_path(&shoot.raws[1]);
    shoot.app.services.write_new = Some(Box::new(move |path: &str, bytes: &[u8]| {
        if path == refused {
            return Err("the disk is full".to_string());
        }
        photocraft_format::atomic_write(std::path::Path::new(path), bytes).map_err(|e| e.to_string())
    }));
    let reply = open_now(&mut shoot);
    assert!(reply.is_err() && shoot.app.raw.is_some(), "{reply:?}");
    assert_eq!((shoot.app.raw_shelf.len(), shoot.app.session.documents().len()), (3, 3), "nothing opens or closes");
    assert!(shoot.app.raw_redevelop.is_empty() && calls(&trashed).is_empty());
    assert_eq!(kept(&shoot.app, 1).map(|s| s.exposure), Some(0.5), "the edit stays");
    assert_eq!(shoot.app.raw_shelf.iter().map(|h| h.raw.trash).collect::<Vec<_>>(), [true, false, true], "the marks stay");
}

#[test]
fn open_moves_marked_raws_only_after_every_open_succeeds() {
    for background in [false, true] {
        let (mut shoot, trashed) = marked_shoot(&format!("marked-{background}"));
        shoot.app.background_jobs = background;
        let reply = open_now(&mut shoot);
        assert!(reply.is_ok(), "{reply:?}");
        if background {
            assert!(calls(&trashed).is_empty(), "nothing moves while a develop runs");
            assert_eq!(shoot.app.session.documents().len(), 3, "nor does the unselected raw close");
            land(&mut shoot);
        }
        assert_eq!(calls(&trashed), [shoot.raws[0].clone(), shoot.raws[2].clone()].into_iter().collect());
        assert_eq!(shoot.app.session.documents().len(), 2);
        assert!(shoot.app.raw.is_none() && shoot.app.raw_shelf.is_empty());
        for i in 0..3 {
            assert_eq!(shoot.settings_on_disk(i).map(|s| s.exposure), Some(0.5), "raw {i} is saved");
        }
    }
}

#[test]
fn a_failed_open_moves_nothing_and_a_retry_honours_every_mark() {
    for background in [false, true] {
        let (mut shoot, trashed) = marked_shoot(&format!("marked-fail-{background}"));
        let good = shoot.app.raw_shelf[1].raw.bytes.replace(Arc::new(b"not a raw file".to_vec()));
        shoot.app.background_jobs = background;
        let reply = open_now(&mut shoot);
        assert!(reply.is_ok(), "raw 0 opens: {reply:?}");
        land(&mut shoot);
        assert!(calls(&trashed).is_empty(), "a failed open moves nothing");
        let place = |app: &PhotocraftApp, path: &str| app.raw_shelf.iter().position(|h| h.raw.path.as_deref() == Some(path));
        let failed = place(&shoot.app, &shoot.raws[1]).expect("the failed raw is back");
        let unselected = place(&shoot.app, &shoot.raws[2]).expect("the unselected raw stays");
        assert!(shoot.app.raw_shelf[unselected].raw.trash, "still marked");
        shoot.app.raw_shelf[failed].raw.bytes = good.clone();
        shoot.app.background_jobs = false;
        if shoot.app.raw.is_none() {
            filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        }
        crate::canvas::testing::frame(&mut shoot.app);
        shoot.ui(json!({"set": {"show": failed}}));
        // The raw on show is a copy of the shelf's, taken before the bytes were put back when it was shown already.
        if let Some(raw) = shoot.app.raw.as_mut().and_then(|s| s.raw_open.as_mut()).filter(|r| r.path.as_deref() == Some(shoot.raws[1].as_str())) {
            raw.bytes = good;
        }
        let reply = open_now(&mut shoot);
        assert!(reply.is_ok(), "{reply:?}");
        assert_eq!(calls(&trashed), [shoot.raws[0].clone(), shoot.raws[2].clone()].into_iter().collect(), "background: {background}");
    }
}

#[test]
fn cancel_after_a_partial_open_moves_nothing() {
    let (mut shoot, trashed) = marked_shoot("marked-cancel");
    shoot.app.raw_shelf[1].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    assert!(open_now(&mut shoot).is_ok());
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    shoot.ui(json!({"cancel": true}));
    assert!(calls(&trashed).is_empty() && shoot.app.raw_shelf.is_empty());
    // The mark Cancel dropped does not come back with a later Done.
    open_read(&mut shoot.app, &shoot.raws[1], &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    assert!(shoot.done().is_ok());
    assert!(calls(&trashed).is_empty(), "Cancel forgot the mark");
}

/// A raw that joins the filmstrip's queue after the dialog opened (one back from a failed open, say) has no tile, so the
/// user can't see it: Done neither closes it nor moves it, and it gets the next dialog.
#[test]
fn done_leaves_a_raw_the_dialog_does_not_show() {
    let (mut shoot, trashed) = marked_shoot("untiled");
    let late = shoot.dir.join("late.nef").to_string_lossy().into_owned();
    std::fs::write(&late, &shoot.dng).unwrap();
    open_read(&mut shoot.app, &late, &shoot.dng);
    shoot.app.raw_shelf.last_mut().unwrap().raw.trash = true;
    let reply = shoot.done();
    assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
    assert_eq!(calls(&trashed), [shoot.raws[0].clone(), shoot.raws[2].clone()].into_iter().collect());
    assert_eq!(shoot.app.raw_shelf.iter().map(|h| (h.raw.path.clone(), h.raw.trash)).collect::<Vec<_>>(), [(Some(late), true)]);
    assert_eq!(shoot.app.session.documents().len(), 1);
}

#[test]
fn an_automation_open_never_moves_files() {
    for background in [false, true] {
        let (mut shoot, trashed) = marked_shoot(&format!("marked-automation-{background}"));
        shoot.app.background_jobs = background;
        shoot.app.automation_input = true;
        let reply = open_now(&mut shoot);
        shoot.app.automation_input = false;
        assert!(reply.is_ok(), "{reply:?}");
        land(&mut shoot);
        assert!(calls(&trashed).is_empty());
        assert!(shoot.raws.iter().all(|p| std::path::Path::new(p).is_file()));
    }
}

/// Another program rates a photo after its tile was read and before the dialog first shows it: the user changed
/// nothing, so Done writes nothing over it and is not refused.
#[test]
fn a_rating_set_elsewhere_before_the_photo_shows_is_left_alone() {
    let mut shoot = Shoot::new("rated-before-shown", "nef", &[Seed::Ours; 2]);
    let path = sidecar_path(&shoot.raws[1]);
    std::fs::write(&path, FOREIGN).unwrap();
    shoot.ui(json!({"set": {"show": 1}}));
    let reply = shoot.done();
    assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), FOREIGN);
}

/// One raw with no sidecar, shown with the Camera Raw Defaults `prefs` sets.
fn auto_shoot(tag: &str, prefs: Value) -> (Shoot, String) {
    let mut shoot = Shoot::new(tag, "nef", &[Seed::Nothing]);
    shoot.ui(json!({"cancel": true}));
    shoot.app.run("prefs.set", json!({"values": prefs})).unwrap();
    let raw = shoot.raws[0].clone();
    open_read(&mut shoot.app, &raw, &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    assert!(!shown(&shoot.app).is_identity(), "Auto changes this photo");
    (shoot, raw)
}

/// A sidecar another program creates beside a photo that opened with Auto gets none of Auto's settings.
#[test]
fn autos_settings_never_go_into_a_sidecar_made_elsewhere() {
    const RATED: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="3"/></rdf:RDF></x:xmpmeta>"#;
    for commit in [false, true] {
        let (mut shoot, raw) = auto_shoot(&format!("auto-made-elsewhere-{commit}"), json!({"rawDefaults.applyAutoTone": true}));
        std::fs::write(sidecar_path(&raw), RATED).unwrap();
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "{reply:?}");
        assert_eq!(std::fs::read_to_string(sidecar_path(&raw)).unwrap(), RATED, "Open: {commit}");
    }
}

/// With sidecars not written on open, Open keeps Auto's settings out of the folder; a user's edit is still saved.
#[test]
fn open_writes_no_sidecar_for_autos_settings_when_automatic_writing_is_off() {
    for edit in [false, true] {
        let (mut shoot, raw) = auto_shoot(&format!("auto-no-writes-{edit}"), json!({"rawDefaults.applyAutoTone": true, "rawDefaults.writeXmpSidecars": false}));
        if edit {
            // Auto's own contrast is `CONTRAST`: a different one is the edit.
            shoot.ui(json!({"set": {"contrast": 40}}));
        }
        let reply = open_now(&mut shoot);
        assert!(reply.is_ok(), "{reply:?}");
        assert_eq!(std::path::Path::new(&sidecar_path(&raw)).exists(), edit, "edited: {edit}; {reply:?} {}", shoot.app.ui.status);
    }
}

/// Three edited raws of `extension`: 0 is shown; `marked` are marked for deletion, `selected` are selected beside it.
fn shoot_with_trash(tag: &str, extension: &str, marked: &[usize], selected: &[usize], refused: Option<usize>) -> (Shoot, Arc<Mutex<Vec<String>>>) {
    let mut shoot = Shoot::new(tag, extension, &[Seed::Nothing; 3]);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let refused = refused.map(|i| shoot.raws[i].clone());
    // The photos asked of the trash. The sidecar that goes with one has tests of its own.
    shoot.app.services.trash = Some(Box::new(move |path: &str| {
        if !path.ends_with(".xmp") {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        }
        if refused.as_deref() == Some(path) { Err("synthetic refusal".to_string()) } else { Ok(()) }
    }));
    shoot.ui(json!({"set": {"selectAll": true}}));
    shoot.ui(json!({"set": {"exposure": 0.5}}));
    shoot.ui(json!({"set": {"select": []}}));
    for i in marked {
        shoot.ui(json!({"set": {"show": i}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
    }
    shoot.ui(json!({"set": {"show": 0}}));
    shoot.ui(json!({"set": {"select": selected}}));
    (shoot, asked)
}

/// An edit of a `.dng`, which gets no sidecar here, refuses a Done or Open that would move any file, whether the
/// edited raw is selected or not, marked or not. Edits and marks stay, and the raw is named.
#[test]
fn an_edit_that_cannot_be_saved_moves_nothing() {
    for (case, marked, selected) in [("selected", &[1][..], &[1, 2][..]), ("unselected", &[1], &[]), ("marked", &[0], &[1, 2])] {
        for commit in [true, false] {
            let (mut shoot, asked) = shoot_with_trash(&format!("unsaved-{case}-{commit}"), "dng", marked, selected, None);
            let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
            assert!(reply.is_err() && shoot.app.raw.is_some(), "{case} {commit}: {reply:?}");
            assert!(shoot.app.ui.status.contains("IMG_0000.dng"), "{}", shoot.app.ui.status);
            assert!(calls(&asked).is_empty(), "{case} {commit}: nothing moves");
            assert_eq!(shoot.app.session.documents().len(), 3);
            assert_eq!(shown(&shoot.app).exposure, 0.5);
            assert_eq!(shoot.app.raw_shelf.iter().map(|h| h.raw.trash).collect::<Vec<_>>(), (0..3).map(|i| marked.contains(&i)).collect::<Vec<_>>());
        }
    }
}

#[test]
fn done_saves_the_edits_of_marked_raws_before_moving_them() {
    let (mut shoot, asked) = shoot_with_trash("done-marked", "nef", &[0, 2], &[1], None);
    let reply = shoot.done();
    assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
    for i in 0..3 {
        assert_eq!(shoot.settings_on_disk(i).map(|s| s.exposure), Some(0.5), "raw {i}");
    }
    assert_eq!(calls(&asked), [shoot.raws[0].clone(), shoot.raws[2].clone()].into_iter().collect());
}

#[test]
fn a_refused_move_of_a_selected_raw_is_reported_beside_the_moved_one() {
    let (mut shoot, asked) = shoot_with_trash("refused-selected", "nef", &[0, 2], &[1], Some(0));
    let reply = open_now(&mut shoot);
    assert!(reply.is_ok(), "{reply:?}");
    assert_eq!(asked.lock().unwrap_or_else(PoisonError::into_inner).len(), 2, "each marked file is asked for once");
    assert!(shoot.app.ui.status_error, "{}", shoot.app.ui.status);
    assert!(shoot.app.ui.status.contains("IMG_0000.nef") && shoot.app.ui.status.contains("IMG_0002.nef"), "{}", shoot.app.ui.status);
}

#[test]
fn a_file_replaced_since_it_was_opened_is_not_moved() {
    let (mut shoot, asked) = shoot_with_trash("replaced", "nef", &[2], &[], None);
    std::fs::write(&shoot.raws[2], b"another photograph").unwrap();
    let reply = shoot.done();
    assert!(reply.as_ref().is_err_and(|refused| refused.contains("IMG_0002.nef")), "its edit is not saved beside the other photograph: {reply:?}");
    assert!(calls(&asked).is_empty() && shoot.app.raw.is_some());
    assert_eq!(std::fs::read(&shoot.raws[2]).unwrap(), b"another photograph");
    assert!(!std::path::Path::new(&sidecar_path(&shoot.raws[2])).exists(), "nothing is written beside it");
}

/// A mark left pending by a failed Open is not acted on by the Done of a dialog that holds none of its raws.
#[test]
fn a_pending_mark_does_not_follow_into_another_dialog() {
    let (mut shoot, asked) = shoot_with_trash("carried", "nef", &[0], &[1], None);
    let late = shoot.dir.join("late.nef").to_string_lossy().into_owned();
    std::fs::write(&late, &shoot.dng).unwrap();
    open_read(&mut shoot.app, &late, &shoot.dng);
    shoot.app.raw_shelf[1].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    assert!(open_now(&mut shoot).is_ok(), "raw 0 opens");
    // The returning raws can't be shown again.
    shoot.app.raw_shelf.retain(|h| h.raw.path.as_deref() == Some(late.as_str()));
    super::dismiss(&mut shoot.app, &shoot.ctx);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    assert!(shoot.done().is_ok());
    assert!(calls(&asked).is_empty());
}

/// The dialog shows and compares with the sidecar as read when the photo joined it: a change made elsewhere to what
/// the user then changes refuses the save.
#[test]
fn a_value_changed_elsewhere_before_the_photo_shows_is_not_overwritten() {
    for (tag, request) in [("rating", json!({"rating": 2})), ("exposure", json!({"exposure": 1.0}))] {
        let mut shoot = Shoot::new(&format!("elsewhere-{tag}"), "nef", &[Seed::Nothing, Seed::Foreign]);
        let path = sidecar_path(&shoot.raws[1]);
        let theirs = FOREIGN.replace("xmp:Rating=\"3\"", "xmp:Rating=\"5\"").replace("+0.50", "+2.00");
        std::fs::write(&path, &theirs).unwrap();
        shoot.ui(json!({"set": {"show": 1}}));
        assert_eq!(shown(&shoot.app).exposure, 0.5, "the settings of the same read as the tile's rating");
        shoot.ui(json!({"set": request}));
        let reply = shoot.done();
        assert!(reply.is_err(), "{tag}: {reply:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs, "{tag}");
    }
}

#[test]
fn a_new_sidecar_needs_the_writer_that_never_replaces() {
    let mut shoot = Shoot::new("no-write-new", "nef", &[Seed::Nothing]);
    let log = shoot.writes.clone();
    shoot.app.services.write = Some(Box::new(move |path: &str, _: &[u8]| {
        log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        Ok(())
    }));
    shoot.app.services.write_new = None;
    shoot.ui(json!({"set": {"contrast": CONTRAST}}));
    let reply = shoot.done();
    assert!(reply.is_err() && shoot.app.raw.is_some(), "{reply:?}");
    assert!(shoot.written().is_empty());
}

/// Leaves `sidecar` with an interrupted write nothing can settle: a damaged backup under the name the library gives it,
/// which the claim file a write leaves behind tells. Returns the backup.
fn interrupt(shoot: &mut Shoot, sidecar: &str) -> PathBuf {
    let backups = shoot.dir.join("backups");
    shoot.app.services.sidecar_backups = Some(backups.clone());
    assert!(photocraft_io::xmp_sidecar::update(std::path::Path::new(sidecar), b"not what it holds", b"new", &backups).is_err());
    let claims: Vec<PathBuf> =
        std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "claim")).collect();
    assert_eq!(claims.len(), 1);
    let backup = claims[0].with_extension("xmpbak");
    std::fs::write(&backup, b"cut short").unwrap();
    backup
}

fn told(shoot: &Shoot, parts: &[&str]) -> bool {
    shoot.app.ui.notices.iter().any(|n| parts.iter().all(|part| n.title.contains(part)))
}

/// Open of the selected raws is refused before anything develops, and the dialog stays.
fn refused_before_development(shoot: &mut Shoot) {
    let documents = shoot.app.session.documents().len();
    let pictures: Vec<_> = shoot.raws.iter().map(|path| pixels(&shoot.app, path)).collect();
    let refused = open_now(shoot).unwrap_err();
    assert!(refused.contains("IMG_0000.nef"), "{refused}");
    assert!(shoot.app.raw.is_some() && shoot.app.raw_redevelop.is_empty());
    assert_eq!(shoot.app.session.documents().len(), documents);
    assert_eq!(pictures, shoot.raws.iter().map(|path| pixels(&shoot.app, path)).collect::<Vec<_>>(), "nothing is developed");
}

/// An unresolved interrupted write refuses Open of an unchanged photo, with Write xmp sidecars on or off: nothing
/// develops, a notice names the backup, and the raw, the sidecar and the backup keep their bytes.
#[test]
fn an_interrupted_write_refuses_open_of_an_unchanged_photo() {
    for write in [false, true] {
        let mut shoot = Shoot::new(&format!("interrupted-{write}"), "nef", &[Seed::Ours]);
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.writeXmpSidecars": write}})).unwrap();
        let sidecar = sidecar_path(&shoot.raws[0]);
        let backup = interrupt(&mut shoot, &sidecar);
        let files = [shoot.raws[0].clone(), sidecar, backup.to_string_lossy().into_owned()];
        let before: Vec<Stamp> = files.iter().map(|p| stamp(p)).collect();
        refused_before_development(&mut shoot);
        assert!(told(&shoot, &["interrupted", &files[2]]), "write: {write}");
        assert_eq!(before, files.iter().map(|p| stamp(p)).collect::<Vec<_>>(), "write: {write}");
    }
}

/// At the start of the app the saves an earlier run left cut off are gone through, whichever photos are opened: one
/// that only the save can have left is undone without a question, and one notice names the others, among them a
/// sidecar that is no longer where it was. Once a run.
#[test]
fn interrupted_saves_are_settled_at_the_start_and_the_rest_are_named() {
    let mut shoot = Shoot::new("start", "nef", &[Seed::Ours; 3]);
    let backups = shoot.dir.join("backups");
    shoot.app.services.sidecar_backups = Some(backups.clone());
    shoot.ui(json!({"cancel": true}));
    let sidecars: Vec<String> = shoot.raws.iter().map(|raw| sidecar_path(raw)).collect();
    let original = std::fs::read(&sidecars[0]).unwrap();
    let intended = xmp::save_sidecar(&cr!(exposure: 1.5), None, &Marks::default()).into_bytes();
    let theirs = xmp::save_sidecar(&cr!(exposure: -1.0), None, &Marks::default()).into_bytes();
    for sidecar in &sidecars {
        photocraft_io::xmp_sidecar::leave_pending(std::path::Path::new(sidecar), &backups, &original, &intended).unwrap();
        std::fs::write(sidecar, &intended[..intended.len() / 2]).unwrap();
    }
    std::fs::write(&sidecars[1], &theirs).unwrap();
    let later = shoot.dir.join("later");
    std::fs::create_dir(&later).unwrap();
    std::fs::rename(&sidecars[2], later.join("IMG_0002.xmp")).unwrap();
    shoot.app.raw_saves_checked = false;
    for _frame in 0..2 {
        super::sidecar::settle_interrupted(&mut shoot.app);
    }
    assert_eq!(std::fs::read(&sidecars[0]).unwrap(), original, "the cut-off save is undone");
    assert_eq!(std::fs::read(&sidecars[1]).unwrap(), theirs, "another program's edit is never undone");
    let notices: Vec<_> = shoot.app.ui.notices.iter().filter(|n| n.title.contains("were interrupted and could not be settled")).collect();
    assert_eq!(notices.len(), 1, "told once");
    let lines = &notices[0].lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines.iter().any(|line| line.contains("IMG_0001.xmp")) && lines.iter().any(|line| line.contains("IMG_0002.xmp")), "{lines:?}");
    assert!(shoot.app.ui.status_error && shoot.app.ui.status.contains("were interrupted"));
}

/// A save that was cut off is undone when the photo is next opened, without a question, where only that save can have
/// left the sidecar as it is: empty, or holding a start of the new bytes that is not a whole packet. A sidecar that
/// may hold another program's edit is never written over: it stays, both versions are kept, and a notice says where.
#[test]
fn an_interrupted_save_is_undone_at_the_next_open_only_where_nothing_else_explains_the_file() {
    for case in ["cut", "empty", "edited elsewhere"] {
        let mut shoot = Shoot::new(&format!("reopen-{}", &case[..3]), "nef", &[Seed::Ours]);
        let sidecar = sidecar_path(&shoot.raws[0]);
        let backups = shoot.dir.join("backups");
        shoot.app.services.sidecar_backups = Some(backups.clone());
        shoot.ui(json!({"cancel": true}));
        assert!(shoot.app.raw_shelf.is_empty());
        let original = std::fs::read(&sidecar).unwrap();
        let intended = xmp::save_sidecar(&cr!(exposure: 1.5), None, &Marks::default()).into_bytes();
        let theirs = xmp::save_sidecar(&cr!(exposure: -1.0), None, &Marks::default()).into_bytes();
        photocraft_io::xmp_sidecar::leave_pending(std::path::Path::new(&sidecar), &backups, &original, &intended).unwrap();
        let left: &[u8] = match case {
            "cut" => &intended[..intended.len() / 2],
            "empty" => b"",
            _ => &theirs,
        };
        // Written into the file, as the save writes.
        std::fs::write(&sidecar, left).unwrap();
        open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
        let told_of_it = told(&shoot, &["An interrupted save of IMG_0000.xmp could not be settled"]);
        let kept = |suffix: &str| {
            let found = std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().path()).find(|p| p.to_string_lossy().ends_with(suffix));
            found.map(|path| std::fs::read(path).unwrap())
        };
        if case == "edited elsewhere" {
            assert_eq!(std::fs::read(&sidecar).unwrap(), theirs, "another program's edit is never undone");
            assert!(told_of_it, "a notice says that both versions are kept");
            assert_eq!((kept(".original.xmp"), kept(".unsaved.xmp")), (Some(original), Some(intended)));
            assert!(kept(".xmpbak").is_some(), "nothing is settled");
        } else {
            assert_eq!(std::fs::read(&sidecar).unwrap(), original, "{case}: the earlier version is back");
            assert!(!told_of_it, "{case}");
            assert!(kept(".xmpbak").is_none() && kept(".kept").is_some(), "{case}: the unsaved version is set aside");
            let raw = &shoot.app.raw_shelf[0].raw;
            assert_eq!(raw.sidecar_seen.as_deref(), Some(&original), "{case}: the photo is read from it");
            assert!(raw.sidecar_unread.is_none(), "{case}");
        }
    }
}

/// The same photo is not saved by Save Images either.
#[test]
fn an_interrupted_write_refuses_save_images() {
    let mut shoot = Shoot::new("interrupted-save-images", "nef", &[Seed::Ours]);
    let sidecar = sidecar_path(&shoot.raws[0]);
    interrupt(&mut shoot, &sidecar);
    let out = shoot.dir.join("out");
    std::fs::create_dir(&out).unwrap();
    shoot.ui(json!({"set": {"saveImages": true}}));
    shoot.ui(json!({"set": {"saveOptions": {"destination": "newLocation", "folder": out, "format": "png"}}}));
    let _ = ui(&mut shoot.app, &shoot.ctx, json!({"set": {"saveImagesSave": true}}));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    assert!(told(&shoot, &["interrupted"]));
}

/// A sidecar that is there and can't be read is not "no sidecar": the photo is not opened, also once the file can be
/// read again, since it was shown without it, and a change is not written over it.
#[test]
fn a_sidecar_not_read_when_the_photo_joined_refuses_open() {
    let (mut app, dng) = raw_app();
    let ctx = app.ctx().clone();
    let dir = std::env::temp_dir().join(format!("photocraft-contract-unread-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = dir.join("IMG_0000.nef").to_string_lossy().into_owned();
    std::fs::write(&raw, &dng).unwrap();
    let sidecar = sidecar_path(&raw);
    std::fs::write(&sidecar, vec![b' '; xmp::MAX_XMP_BYTES + 1]).unwrap();
    open_read(&mut app, &raw, &dng);
    filmstrip::open_held(&mut app, &ctx, 0).unwrap();
    let mut shoot = Shoot { app, ctx, dir, raws: vec![raw], dng, raws_before: Vec::new(), sidecars_before: Vec::new(), writes: Arc::default() };
    let theirs = xmp::save_sidecar(&cr!(exposure: 0.5), None, &Marks::default());
    std::fs::write(&sidecar, &theirs).unwrap();
    refused_before_development(&mut shoot);
    assert!(told(&shoot, &["Could not read IMG_0000.xmp"]));
    shoot.ui(json!({"set": {"contrast": CONTRAST}}));
    assert!(shoot.done().is_err() && shoot.app.raw.is_some());
    assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), theirs);
}

/// A sidecar that can't be read, or looked up, when Open is chosen refuses it too.
#[test]
fn a_sidecar_that_fails_at_open_refuses_it() {
    for case in ["read", "lookup"] {
        let mut shoot = Shoot::new(&format!("unread-at-open-{case}"), "nef", &[Seed::Nothing]);
        if case == "read" {
            std::fs::create_dir(sidecar_path(&shoot.raws[0])).unwrap();
            refused_before_development(&mut shoot);
        } else {
            // A name too long to be looked up at all.
            let long = shoot.dir.join(format!("{}.nef", "x".repeat(300))).to_string_lossy().into_owned();
            shoot.app.raw_shelf[0].raw.path = Some(long.clone());
            shoot.app.raw.as_mut().and_then(|s| s.raw_open.as_mut()).unwrap().path = Some(long);
            assert!(open_now(&mut shoot).is_err() && shoot.app.raw.is_some() && shoot.app.raw_redevelop.is_empty());
        }
        assert!(told(&shoot, &["Could not read"]), "{case}");
    }
}

/// Without the dialog there is nothing to keep: the raw still opens, and a notice says what stands in the way.
#[test]
fn a_raw_opened_without_the_dialog_is_told_of_an_interrupted_write_or_an_unread_sidecar() {
    for case in ["interrupted", "Could not read"] {
        let mut shoot = Shoot::new(&format!("bypass-unsettled-{}", case.len()), "nef", &[Seed::Nothing]);
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": false}})).unwrap();
        let raw = shoot.dir.join("BYPASS.nef").to_string_lossy().into_owned();
        std::fs::write(&raw, &shoot.dng).unwrap();
        let sidecar = sidecar_path(&raw);
        if case == "interrupted" {
            std::fs::write(&sidecar, b"partly written").unwrap();
            interrupt(&mut shoot, &sidecar);
        } else {
            std::fs::create_dir(&sidecar).unwrap();
        }
        open_read(&mut shoot.app, &raw, &shoot.dng);
        assert!(told(&shoot, &[case]), "{case}");
        assert!(case != "interrupted" || std::fs::read(&sidecar).unwrap() == b"partly written");
    }
}

/// Without the dialog, a whole-looking sidecar with an unresolved write gives the raw neither its settings nor its
/// crop, also under a control request, which settles nothing: the pixels and size are those of a raw with no sidecar.
#[test]
fn a_raw_opened_without_the_dialog_applies_nothing_of_an_unresolved_sidecar() {
    let theirs = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:ProcessVersion="11.0" crs:Exposure2012="+2.00" crs:HasCrop="True" crs:CropTop="0.25" crs:CropLeft="0.125" crs:CropBottom="0.75" crs:CropRight="0.625" crs:CropAngle="0"/></rdf:RDF></x:xmpmeta>"#;
    let mut shoot = Shoot::new("bypass-unresolved", "nef", &[Seed::Nothing]);
    shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": false}})).unwrap();
    let dng = shoot.dng.clone();
    let open = |shoot: &mut Shoot, stem: &str, sidecar: Option<&str>, unresolved: bool, automation: bool| {
        let raw = shoot.dir.join(format!("{stem}.nef")).to_string_lossy().into_owned();
        std::fs::write(&raw, &dng).unwrap();
        if let Some(text) = sidecar {
            std::fs::write(sidecar_path(&raw), text).unwrap();
        }
        let backup = unresolved.then(|| {
            // Each case has its own backup folder: the helper expects one claim.
            shoot.dir = shoot.dir.join(stem);
            std::fs::create_dir(&shoot.dir).unwrap();
            let backup = interrupt(shoot, &sidecar_path(&raw));
            shoot.dir.pop();
            backup
        });
        shoot.app.automation_input = automation;
        open_read(&mut shoot.app, &raw, &dng);
        shoot.app.automation_input = false;
        let st = shoot.app.session.active().unwrap();
        let surface = st.doc.layers.iter().find_map(|l| l.surface()).unwrap();
        let (w, h) = (st.doc.size.width, st.doc.size.height);
        let pixels: Vec<[f32; 4]> = (0..h as i32).flat_map(|y| (0..w as i32).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y)).collect();
        if let Some(backup) = backup {
            assert_eq!(std::fs::read(backup).unwrap(), b"cut short", "{stem}: the record is kept");
            assert_eq!(Some(std::fs::read_to_string(sidecar_path(&raw)).unwrap().as_str()), sidecar, "{stem}: not written");
        }
        ((w, h), pixels)
    };
    let plain = open(&mut shoot, "PLAIN", None, false, false);
    let settled = open(&mut shoot, "SETTLED", Some(theirs), false, false);
    assert_eq!((plain.0, settled.0), ((48, 32), (24, 16)), "a whole sidecar does crop");
    let exposed = theirs.replace(r#"crs:HasCrop="True""#, r#"crs:HasCrop="False""#);
    assert!(open(&mut shoot, "EXPOSED", Some(&exposed), false, false) != plain, "and does change the pixels");
    for (stem, automation) in [("HELD", false), ("ASKED", true)] {
        shoot.app.ui.notices.clear();
        let opened = open(&mut shoot, stem, Some(theirs), true, automation);
        assert!(opened == plain, "{stem}: {:?}", opened.0);
        assert!(told(&shoot, &["default settings", stem]), "{stem}");
    }
}

/// After a write that could not be verified, finding the file holding it makes it the comparison: going back to the
/// earlier value is written.
#[test]
fn a_value_reverted_after_an_unverified_write_is_saved() {
    let mut shoot = Shoot::new("unverified", "nef", &[Seed::Ours]);
    let params = cr!(shown(&shoot.app) => contrast: CONTRAST);
    let bytes = xmp::save_sidecar(&params, None, &Marks::default()).into_bytes();
    std::fs::write(sidecar_path(&shoot.raws[0]), &bytes).unwrap();
    let marks = Marks::default();
    let seen = Some(Arc::new(bytes.clone()));
    let unconfirmed = Arc::new(super::sidecar::Unconfirmed { bytes, params, marks, seen });
    let shown_raw = shoot.app.raw.as_mut().and_then(|s| s.raw_open.as_mut()).unwrap();
    shown_raw.unconfirmed = Some(unconfirmed.clone());
    shoot.app.raw_shelf[0].raw.unconfirmed = Some(unconfirmed);
    let reply = shoot.done();
    assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
    assert_eq!(shoot.settings_on_disk(0).map(|s| s.contrast), Some(0.0));
}

/// The same after an unverified write of a rating to a raw never shown and not selected: putting the rating back is
/// written.
#[test]
fn an_unverified_rating_of_an_unshown_raw_is_put_back() {
    let mut shoot = Shoot::new("unverified-unshown", "nef", &[Seed::Nothing, Seed::Ours]);
    let path = sidecar_path(&shoot.raws[1]);
    let params = cr!(exposure: 0.5);
    let marks = Marks { rating: 4, label: None };
    let bytes = xmp::save_sidecar(&params, None, &marks).into_bytes();
    std::fs::write(&path, &bytes).unwrap();
    let seen = Some(Arc::new(bytes.clone()));
    shoot.app.raw_shelf[1].raw.unconfirmed = Some(Arc::new(super::sidecar::Unconfirmed { bytes, params, marks, seen }));
    shoot.ui(json!({"set": {"select": []}}));
    let reply = open_now(&mut shoot);
    assert!(reply.is_ok(), "{reply:?}");
    let mut loaded = CameraRaw::default();
    let report = xmp::load(&mut loaded, &std::fs::read(&path).unwrap()).unwrap();
    assert_eq!((report.marks.rating, loaded.exposure), (0, 0.5));
}

/// A raw with no file (as on the web) has nowhere to keep an edit, so leaving it out of an Open is refused.
#[test]
fn an_unselected_edit_of_a_raw_without_a_file_refuses_open() {
    let mut shoot = Shoot::new("pathless", "nef", &[Seed::Nothing; 2]);
    shoot.ui(json!({"set": {"selectAll": true}}));
    shoot.ui(json!({"set": {"exposure": 0.5}}));
    shoot.ui(json!({"set": {"select": []}}));
    shoot.app.raw_shelf[1].raw.path = None;
    let reply = open_now(&mut shoot);
    assert!(reply.is_err() && shoot.app.raw.is_some(), "{reply:?}");
    assert!(shoot.app.ui.status.contains("IMG_0001.nef"), "{}", shoot.app.ui.status);
    assert_eq!(shoot.app.session.documents().len(), 2);
    assert_eq!(kept(&shoot.app, 1).map(|s| s.exposure), Some(0.5), "the edit stays");
}

/// A marked raw whose file could not be looked at when it joined the dialog is not moved once there is one, and its edit
/// is not written beside that one: it stays in the dialog.
#[test]
fn a_file_not_seen_when_it_was_opened_is_not_moved() {
    let (mut shoot, asked) = shoot_with_trash("unseen", "nef", &[2], &[], None);
    shoot.app.raw_shelf[2].raw.file = None;
    let reply = shoot.done();
    assert!(reply.as_ref().is_err_and(|refused| refused.contains("IMG_0002.nef")), "{reply:?}");
    assert!(calls(&asked).is_empty() && shoot.app.raw.is_some());
    assert!(std::path::Path::new(&shoot.raws[2]).exists() && !std::path::Path::new(&sidecar_path(&shoot.raws[2])).exists());
}

/// Owner decision: a DNG is not modified, and an edit of one that can't be saved refuses Open and Done, with no delete
/// mark anywhere.
#[test]
fn an_edited_dng_that_cannot_be_saved_is_refused_with_no_marks() {
    for commit in [true, false] {
        let mut shoot = Shoot::new(&format!("dng-alone-{commit}"), "dng", &[Seed::Nothing]);
        shoot.ui(json!({"set": {"contrast": CONTRAST}}));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_err() && shoot.app.raw.is_some(), "Open: {commit}: {reply:?}");
        assert!(shoot.app.ui.status.contains("IMG_0000.dng"), "{}", shoot.app.ui.status);
        assert_eq!(shown(&shoot.app).contrast, CONTRAST);
    }
}

/// The rating, label and edit of a marked photo are in its sidecar when the trash is asked for it.
#[test]
fn a_marked_photo_is_saved_on_disk_before_its_move() {
    // One entry a call, so that a second move of a file shows.
    type Found = Vec<(String, (i8, Option<String>, f32))>;
    for commit in [true, false] {
        let mut shoot = Shoot::new(&format!("saved-first-{commit}"), "nef", &[Seed::Nothing; 3]);
        // What each sidecar held at the moment of the move: rating, label, exposure.
        let found: Arc<Mutex<Found>> = Arc::default();
        let log = found.clone();
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            // The sidecar follows its raw, and is not looked into.
            if path.ends_with(".xmp") {
                return Ok(());
            }
            let mut settings = CameraRaw::default();
            let report = std::fs::read(sidecar_path(path)).ok().and_then(|bytes| xmp::load(&mut settings, &bytes).ok());
            let entry = report.map_or((0, None, 0.0), |r| (r.marks.rating, r.marks.label, settings.exposure));
            log.lock().unwrap_or_else(PoisonError::into_inner).push((path.to_string(), entry));
            Ok(())
        }));
        // Raw 1 has only a rating and a label, raw 2 only an edit.
        shoot.ui(json!({"set": {"show": 1}}));
        shoot.ui(json!({"set": {"rating": 4}}));
        shoot.ui(json!({"set": {"label": "approved"}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        shoot.ui(json!({"set": {"show": 2}}));
        shoot.ui(json!({"set": {"exposure": 0.5}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        shoot.ui(json!({"set": {"show": 0}}));
        shoot.ui(json!({"set": {"select": []}}));
        let label = super::hosted(&shoot.app).unwrap().workspace().items()[1].label.map(|label| label.xmp_name().to_owned());
        assert!(label.is_some());
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "Open: {commit}: {reply:?}");
        let expected = vec![(shoot.raws[1].clone(), (4, label, 0.0)), (shoot.raws[2].clone(), (0, None, 0.5))];
        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner).clone();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(found, expected, "Open: {commit}");
    }
}

/// A rating that can't be saved keeps a marked photo where it is: the Done or Open is refused.
#[test]
fn a_marked_photo_whose_rating_cannot_be_saved_is_not_moved() {
    for commit in [true, false] {
        let (mut shoot, asked) = shoot_with_trash(&format!("unsaved-rating-{commit}"), "dng", &[], &[], None);
        shoot.ui(json!({"set": {"select": []}}));
        // A fresh shoot without edits, so only the rating is in the way.
        shoot.ui(json!({"cancel": true}));
        for path in shoot.raws.clone() {
            open_read(&mut shoot.app, &path, &shoot.dng);
        }
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        shoot.ui(json!({"set": {"show": 1}}));
        shoot.ui(json!({"set": {"rating": 4}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        shoot.ui(json!({"set": {"show": 0}}));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_err() && shoot.app.raw.is_some(), "Open: {commit}: {reply:?}");
        assert!(shoot.app.ui.status.contains("IMG_0001.dng"), "{}", shoot.app.ui.status);
        assert!(calls(&asked).is_empty());
    }
}

/// Another file of the same length put at a marked path, with the old one's times, is not the photo that was opened.
#[test]
fn a_same_size_replacement_with_the_same_times_is_not_moved() {
    let (mut shoot, asked) = shoot_with_trash("same-size", "nef", &[2], &[], None);
    let path = PathBuf::from(&shoot.raws[2]);
    let old = std::fs::metadata(&path).unwrap();
    let other = shoot.dir.join("other.tmp");
    let mut bytes = shoot.dng.clone();
    bytes.reverse();
    std::fs::write(&other, &bytes).unwrap();
    let times = std::fs::FileTimes::new().set_modified(old.modified().unwrap());
    #[cfg(windows)]
    let times = std::os::windows::fs::FileTimesExt::set_created(times, old.created().unwrap());
    std::fs::OpenOptions::new().write(true).open(&other).unwrap().set_times(times).unwrap();
    std::fs::rename(&other, &path).unwrap();
    let new = std::fs::metadata(&path).unwrap();
    assert_eq!((new.len(), new.modified().unwrap()), (old.len(), old.modified().unwrap()));
    #[cfg(windows)]
    assert_eq!(new.created().unwrap(), old.created().unwrap());
    let reply = shoot.done();
    assert!(reply.as_ref().is_err_and(|refused| refused.contains("IMG_0002.nef")), "{reply:?}");
    assert!(calls(&asked).is_empty() && shoot.app.raw.is_some());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(!std::path::Path::new(&sidecar_path(&shoot.raws[2])).exists(), "nothing is written beside it");
}

/// A photo with no identity from when it joined is not moved, even if none can be read now either.
#[test]
fn a_photo_without_an_identity_is_never_given_to_the_trash() {
    let (mut shoot, asked) = shoot_with_trash("no-identity", "nef", &[2], &[], None);
    shoot.app.raw_shelf[2].raw.file = None;
    std::fs::remove_file(&shoot.raws[2]).unwrap();
    let reply = shoot.done();
    assert!(reply.as_ref().is_err_and(|refused| refused.contains("IMG_0002.nef")), "{reply:?}");
    assert!(calls(&asked).is_empty() && shoot.app.raw.is_some(), "its edit stays in the dialog");
}

/// A link is not moved. Skipped where the system refuses to make one.
#[test]
fn a_link_is_not_moved() {
    let mut shoot = Shoot::new("link", "nef", &[Seed::Nothing]);
    let link = shoot.dir.join("link.nef");
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&shoot.raws[0], &link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(&shoot.raws[0], &link);
    if let Err(e) = made {
        eprintln!("a_link_is_not_moved skipped: {e}");
        return;
    }
    let link = link.to_string_lossy().into_owned();
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    shoot.app.services.trash = Some(Box::new(move |path: &str| {
        log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        Ok(())
    }));
    shoot.ui(json!({"cancel": true}));
    open_read(&mut shoot.app, &link, &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    shoot.ui(json!({"set": {"markedForDeletion": true}}));
    let reply = shoot.done();
    assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
    assert!(calls(&asked).is_empty());
}

/// After a failed Open the mark of a photo still in the filmstrip shows on its tile and can be taken off.
#[test]
fn after_a_failed_open_a_mark_shows_and_can_be_taken_off() {
    for background in [false, true] {
        let (mut shoot, asked) = shoot_with_trash(&format!("unmark-{background}"), "nef", &[2], &[1], None);
        shoot.app.raw_shelf[1].raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
        shoot.app.background_jobs = background;
        assert!(open_now(&mut shoot).is_ok(), "raw 0 opens");
        land(&mut shoot);
        if shoot.app.raw.is_none() {
            filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        }
        crate::canvas::testing::frame(&mut shoot.app);
        let place = shoot.app.raw_shelf.iter().position(|h| h.raw.path.as_deref() == Some(shoot.raws[2].as_str())).unwrap();
        let marked = |app: &PhotocraftApp| super::hosted(app).unwrap().workspace().items()[place].delete;
        assert!(marked(&shoot.app), "the mark shows");
        shoot.ui(json!({"set": {"show": place}}));
        shoot.ui(json!({"set": {"markedForDeletion": false}}));
        assert!(!marked(&shoot.app));
        let reply = shoot.done();
        assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
        assert!(calls(&asked).is_empty(), "background: {background}");
    }
}

/// A new sidecar that is not on disk after its write keeps the marked photo where it is.
#[test]
fn a_marked_photo_whose_new_sidecar_is_not_on_disk_is_not_moved() {
    let (mut shoot, asked) = shoot_with_trash("not-on-disk", "nef", &[2], &[], None);
    shoot.app.services.write_new = Some(Box::new(|_: &str, _: &[u8]| Ok(())));
    let reply = shoot.done();
    assert!(reply.is_err() && shoot.app.raw.is_some(), "{reply:?}");
    assert!(calls(&asked).is_empty());
}

/// A demosaic choice can't be kept in a sidecar, so a marked photo with one is not moved.
#[test]
fn a_marked_photo_with_a_demosaic_choice_is_not_moved() {
    for commit in [true, false] {
        let (mut shoot, asked) = shoot_with_trash(&format!("demosaic-{commit}"), "nef", &[0], &[], None);
        menu(&mut shoot.app, &shoot.ctx, "filter.cameraRaw", &json!({"ui": {"demosaic": "bilinear"}})).unwrap().unwrap();
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_err() && shoot.app.raw.is_some(), "Open: {commit}: {reply:?}");
        assert!(calls(&asked).is_empty());
        let said = shoot.app.ui.status.clone();
        assert!(said.contains("IMG_0000.nef") && said.contains("demosaic method") && said.contains("marked for deletion"), "{said}");
        assert!(!said.contains("could not be saved"), "the reason is named: {said}");
    }
}

/// With the Camera Raw Defaults' Auto, putting a marked photo back to the defaults is an edit: it is on disk before the
/// move.
#[test]
fn a_marked_photo_put_back_from_auto_to_the_defaults_is_saved_before_its_move() {
    for commit in [true, false] {
        let mut shoot = Shoot::new(&format!("auto-reset-{commit}"), "nef", &[Seed::Nothing]);
        shoot.ui(json!({"cancel": true}));
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": true, "rawDefaults.writeXmpSidecars": false}})).unwrap();
        open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        let had: Arc<Mutex<Vec<bool>>> = Arc::default();
        let log = had.clone();
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            // Asked for the raw: its sidecar follows it.
            if !path.ends_with(".xmp") {
                log.lock().unwrap_or_else(PoisonError::into_inner).push(std::path::Path::new(&sidecar_path(path)).exists());
            }
            Ok(())
        }));
        let auto = serde_json::to_value(shown(&shoot.app)).unwrap();
        let plain = serde_json::to_value(CameraRaw::default()).unwrap();
        assert_ne!(auto, plain, "Auto changes this picture");
        for (key, value) in plain.as_object().unwrap() {
            if auto.get(key) != Some(value) {
                shoot.ui(json!({"set": {key.as_str(): value}}));
            }
        }
        assert!(shown(&shoot.app).is_identity());
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "Open: {commit}: {reply:?}");
        assert_eq!(*had.lock().unwrap_or_else(PoisonError::into_inner), [true], "Open: {commit}");
    }
}

/// Raw 0, marked, opens and raw 1 fails: the returning dialog, with raw 0 listed as still marked.
fn partly_failed(tag: &str, background: bool) -> (Shoot, Arc<Mutex<Vec<String>>>) {
    let (mut shoot, asked) = shoot_with_trash(tag, "nef", &[0], &[1], None);
    let good = shoot.app.raw_shelf[1].raw.bytes.replace(Arc::new(b"not a raw file".to_vec()));
    shoot.app.background_jobs = background;
    assert!(open_now(&mut shoot).is_ok(), "raw 0 opens");
    land(&mut shoot);
    shoot.app.raw_shelf.iter_mut().find(|h| h.raw.path.as_deref() == Some(shoot.raws[1].as_str())).unwrap().raw.bytes = good;
    // The returning dialog, shown with the file readable again.
    super::dismiss(&mut shoot.app, &shoot.ctx);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
    (shoot, asked)
}

fn listed(shoot: &Shoot) -> Value {
    super::describe(&shoot.app)["openedStillMarked"].clone()
}

/// Owner decision: a photo that opened while another open failed is still marked, listed in the returning dialog, and
/// moved when that closes with Done or Open. Its document stays open.
#[test]
fn a_marked_photo_that_opened_stays_marked_until_the_returning_dialog_closes() {
    for (background, commit) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut shoot, asked) = partly_failed(&format!("carried-{background}-{commit}"), background);
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]), "background: {background}");
        assert!(calls(&asked).is_empty());
        let documents = shoot.app.session.documents().len();
        // Raw 0's document is the only one no tile holds.
        let opened = shoot.app.session.documents().iter().find(|st| !shoot.app.raw_shelf.iter().any(|h| h.raw.document == st.doc.id)).unwrap().doc.clone();
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "{reply:?}");
        land(&mut shoot);
        let now = shoot.app.session.documents().iter().find(|st| st.doc.id == opened.id).map(|st| st.doc.clone());
        assert!(now.is_some_and(|now| Arc::ptr_eq(&now, &opened)), "not developed again, nor closed");
        assert_eq!(calls(&asked), [shoot.raws[0].clone()].into_iter().collect(), "background: {background}, Open: {commit}");
        // Open develops the shown raw and closes the other; Done closes both. Raw 0's document is left alone.
        assert_eq!(shoot.app.session.documents().len(), documents - if commit { 1 } else { 2 });
    }
}

/// The listed mark can be taken off, with its box in the dialog or by a control request.
#[test]
fn a_listed_mark_can_be_taken_off() {
    for clicked in [true, false] {
        let (mut shoot, asked) = partly_failed(&format!("take-off-{clicked}"), false);
        if clicked {
            crate::canvas::testing::frame(&mut shoot.app);
            let at = shoot.app.ctx().data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("raw-carried", "IMG_0000.nef")))).unwrap();
            let pos = egui::pos2(at.left() + 6.0, at.center().y);
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            crate::canvas::testing::raw_frame(&mut shoot.app, vec![egui::Event::PointerMoved(pos)]);
            crate::canvas::testing::raw_frame(&mut shoot.app, vec![button(true)]);
            crate::canvas::testing::raw_frame(&mut shoot.app, vec![button(false)]);
        } else {
            shoot.ui(json!({"keepOpened": "IMG_0000.nef"}));
        }
        assert_eq!(listed(&shoot), json!([]), "clicked: {clicked}");
        let reply = shoot.done();
        assert!(reply.is_ok(), "{reply:?}");
        assert!(calls(&asked).is_empty());
    }
}

/// Cancel of the returning dialog moves nothing and leaves the opened document.
#[test]
fn cancel_of_the_returning_dialog_keeps_the_listed_photo() {
    let (mut shoot, asked) = partly_failed("carried-cancel", false);
    shoot.ui(json!({"cancel": true}));
    assert!(calls(&asked).is_empty());
    assert_eq!(shoot.app.session.documents().len(), 1, "raw 0's document stays");
    assert!(shoot.app.raw_after_open.marked.is_empty());
}

/// The pending mark belongs to the returning review: the Done of a dialog with other photos does not move it.
#[test]
fn a_listed_mark_is_not_carried_to_an_unrelated_dialog() {
    let (mut shoot, asked) = partly_failed("unrelated", false);
    let other = shoot.dir.join("OTHER.nef").to_string_lossy().into_owned();
    std::fs::write(&other, &shoot.dng).unwrap();
    // The returning review goes without Done, Open or Cancel.
    super::dismiss(&mut shoot.app, &shoot.ctx);
    shoot.app.raw_shelf.clear();
    open_read(&mut shoot.app, &other, &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    assert_eq!(listed(&shoot), json!([]));
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert!(calls(&asked).is_empty());
}

/// A marked file opened again while its develop still runs is not moved from under the new dialog.
#[test]
fn a_marked_photo_opened_again_while_it_develops_is_not_moved() {
    let (mut shoot, asked) = shoot_with_trash("opened-again", "nef", &[0], &[], None);
    shoot.app.background_jobs = true;
    assert!(open_now(&mut shoot).is_ok());
    assert!(!shoot.app.raw_redevelop.is_empty(), "the develop has not landed");
    shoot.app.background_jobs = false;
    let waiting = shoot.app.raw_shelf.len();
    open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
    assert_eq!(shoot.app.raw_shelf.len(), waiting + 1, "the file waits in a new dialog");
    land(&mut shoot);
    assert!(calls(&asked).is_empty());
    assert!(shoot.app.ui.status.contains("IMG_0000.nef"), "{}", shoot.app.ui.status);
}

/// Under "ignore sidecars", Done does not tell the user to Open where Open would refuse too.
#[test]
fn the_ignore_sidecars_notice_only_advises_an_open_that_can_work() {
    for (case, extension, marked) in [("dng", "dng", false), ("marked", "nef", true)] {
        let mut shoot = Shoot::new(&format!("advice-{case}"), extension, &[Seed::Nothing]);
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true}})).unwrap();
        shoot.ui(json!({"set": {"contrast": CONTRAST}}));
        if marked {
            shoot.ui(json!({"set": {"markedForDeletion": true}}));
        }
        let refused = shoot.done().unwrap_err();
        assert!(!refused.contains("Choose Open"), "{case}: {refused}");
        assert!(open_now(&mut shoot).is_err(), "{case}: Open refuses it too");
    }
}

/// How many notices say that the delete mark of raw 0 was removed.
fn dropped_notices(shoot: &Shoot) -> usize {
    let said = |(title, lines, _): &(String, Vec<String>, crate::notices::Tone)| {
        let text = format!("{title} {}", lines.join(" "));
        text.contains("delete mark was removed") && text.contains("IMG_0000.nef")
    };
    crate::notices::shown(&shoot.app, &shoot.ctx).iter().filter(|n| said(n)).count()
}

/// Another develop of the same Open that has not landed.
fn still_developing(shoot: &mut Shoot) -> photocraft_engine::jobs::JobId {
    let job = photocraft_engine::jobs::JobId(u64::MAX);
    let other = shoot.app.raw_shelf[0].raw.clone();
    shoot.app.raw_redevelop.push(super::open::Redevelop::standing(job, other));
    job
}

/// The develop `job` ends with `outcome`.
fn end_develop(shoot: &mut Shoot, job: photocraft_engine::jobs::JobId, outcome: photocraft_engine::jobs::JobOutcome) {
    let event = photocraft_engine::jobs::JobEvent { id: job, command: String::new(), label: String::new(), document: None, outcome, error: None };
    assert!(super::open::on_redevelop_event(&mut shoot.app, &event));
}

/// A develop of the same Open that still runs does not hide the photo that already opened, but Done moves and closes
/// nothing. When that develop then fails or is cancelled, still nothing has moved, then or later, and the marks and
/// edits are kept.
#[test]
fn a_photo_that_opened_is_listed_while_another_develop_runs() {
    use photocraft_engine::jobs::JobOutcome;
    for (case, outcome) in [("failed", JobOutcome::Failed("injected".to_string())), ("cancelled", JobOutcome::Cancelled)] {
        let (mut shoot, asked) = partly_failed(&format!("still-running-{case}"), false);
        let job = still_developing(&mut shoot);
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]));
        let (documents, waiting) = (shoot.app.session.documents().len(), shoot.app.raw_shelf.len());
        let reply = shoot.done();
        assert!(reply.as_ref().is_err_and(|e| e.contains("still developing")), "{case}: {reply:?}");
        assert!(calls(&asked).is_empty(), "{case}");
        assert!(shoot.app.raw.is_some());
        assert_eq!((shoot.app.session.documents().len(), shoot.app.raw_shelf.len()), (documents, waiting), "{case}");
        end_develop(&mut shoot, job, outcome);
        land(&mut shoot);
        assert!(calls(&asked).is_empty(), "{case}");
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]), "{case}: still marked");
        assert_eq!(shown(&shoot.app).exposure, 0.5, "{case}: the edit is kept");
    }
}

/// Once the sibling develop has succeeded, the refused Done does nothing by itself; one explicit Done moves the photo
/// once.
#[test]
fn a_develop_that_succeeds_allows_one_explicit_completion() {
    let (mut shoot, asked) = partly_failed("then-succeeds", false);
    let job = still_developing(&mut shoot);
    // The other raw's failure came in while this develop was running.
    filmstrip::settle_open(&mut shoot.app, true);
    assert!(shoot.done().is_err());
    shoot.app.raw_redevelop.retain(|r| r.job != job);
    filmstrip::settle_open(&mut shoot.app, false);
    assert!(calls(&asked).is_empty(), "no deferred move");
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    land(&mut shoot);
    assert_eq!(*asked.lock().unwrap_or_else(PoisonError::into_inner), [shoot.raws[0].clone()]);
}

/// Open is refused too while a develop runs, so a retry cannot answer for a failure among develops that have not all
/// ended.
#[test]
fn a_retry_waits_for_the_last_develop() {
    let (mut shoot, asked) = partly_failed("retry-running", false);
    let job = still_developing(&mut shoot);
    filmstrip::settle_open(&mut shoot.app, true);
    let documents = shoot.app.session.documents().len();
    let reply = open_now(&mut shoot);
    assert!(reply.as_ref().is_err_and(|e| e.contains("still developing")), "{reply:?}");
    assert_eq!(shoot.app.session.documents().len(), documents);
    shoot.app.raw_redevelop.retain(|r| r.job != job);
    filmstrip::settle_open(&mut shoot.app, false);
    assert!(calls(&asked).is_empty(), "the failure it waited through moves nothing");
    assert!(open_now(&mut shoot).is_ok());
    assert_eq!(calls(&asked), [shoot.raws[0].clone()].into_iter().collect());
}

/// A mark belongs to the Open it opened from. A raw that joins a retry does not take it over: once nothing of that
/// Open waits, the mark is set aside and the later dialog cannot move the photo.
#[test]
fn a_raw_that_joins_a_retry_does_not_inherit_the_mark() {
    let (mut shoot, asked) = partly_failed("joins", false);
    let other = shoot.dir.join("OTHER.nef").to_string_lossy().into_owned();
    std::fs::write(&other, &shoot.dng).unwrap();
    super::dismiss(&mut shoot.app, &shoot.ctx);
    open_read(&mut shoot.app, &other, &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]), "raw 1 of its Open is in the dialog");
    shoot.app.raw_shelf.iter_mut().find(|h| h.raw.path.as_deref() == Some(other.as_str())).unwrap().raw.bytes = Some(Arc::new(b"not a raw file".to_vec()));
    // Every raw left is selected and edited, so the one that joined has to be developed again, which fails.
    shoot.ui(json!({"set": {"selectAll": true}}));
    shoot.ui(json!({"set": {"exposure": 0.7}}));
    assert!(open_now(&mut shoot).is_ok(), "raw 1 opens");
    if shoot.app.raw.is_none() {
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    }
    assert_eq!(shoot.app.raw_shelf.len(), 1, "only the raw that joined is left");
    assert_eq!(listed(&shoot), json!([]));
    assert_eq!(dropped_notices(&shoot), 1);
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert!(calls(&asked).is_empty());
}

/// Two listed photos of the same name are told apart: the name alone is refused and changes nothing, a docId takes off
/// exactly one mark.
#[test]
fn keep_opened_takes_the_mark_off_one_photo_only() {
    let (mut shoot, asked) = shoot_with_trash("same-name", "nef", &[0, 2], &[1, 2], None);
    for held in &mut shoot.app.raw_shelf {
        if held.raw.path.as_deref() == Some(shoot.raws[2].as_str()) {
            held.raw.name = "IMG_0000.nef".to_string();
        }
    }
    let good = shoot.app.raw_shelf[1].raw.bytes.replace(Arc::new(b"not a raw file".to_vec()));
    assert!(open_now(&mut shoot).is_ok(), "raws 0 and 2 open");
    shoot.app.raw_shelf[0].raw.bytes = good;
    super::dismiss(&mut shoot.app, &shoot.ctx);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
    assert_eq!(listed(&shoot), json!(["IMG_0000.nef", "IMG_0000.nef"]));
    // Their boxes in the dialog carry their paths.
    for raw in [&shoot.raws[0], &shoot.raws[2]] {
        assert!(shoot.app.ctx().data(|data| data.get_temp::<egui::Rect>(egui::Id::unique(("raw-carried", raw)))).is_some(), "{raw}");
    }
    let refused = menu(&mut shoot.app, &shoot.ctx, "filter.cameraRaw", &json!({"ui": {"keepOpened": "IMG_0000.nef"}})).unwrap();
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(listed(&shoot), json!(["IMG_0000.nef", "IMG_0000.nef"]));
    let photos = super::describe(&shoot.app)["openedStillMarkedPhotos"].clone();
    let second = photos.as_array().unwrap().iter().find(|p| p["path"] == json!(shoot.raws[2])).unwrap()["docId"].clone();
    shoot.ui(json!({"keepOpened": second}));
    assert_eq!(super::describe(&shoot.app)["openedStillMarkedPhotos"][0]["path"], json!(shoot.raws[0]));
    assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]));
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert_eq!(calls(&asked), [shoot.raws[0].clone()].into_iter().collect());
}

/// Cancel of the returning dialog takes the listed mark with it, even while another develop still runs: nothing moves
/// when that lands.
#[test]
fn cancel_while_a_develop_runs_drops_the_listed_mark() {
    let (mut shoot, asked) = partly_failed("cancel-running", false);
    let job = still_developing(&mut shoot);
    assert!(shoot.done().is_err());
    shoot.ui(json!({"cancel": true}));
    assert!(shoot.app.raw_after_open.marked.is_empty());
    shoot.app.raw_redevelop.retain(|r| r.job != job);
    filmstrip::settle_open(&mut shoot.app, false);
    assert!(calls(&asked).is_empty());
}

/// A is marked and opened, B fails and comes back with no tile in the dialog of the unrelated C, and D, of the same
/// Open as A and B, is still developing.
fn joined_late(tag: &str) -> (Shoot, Arc<Mutex<Vec<String>>>, photocraft_engine::jobs::JobId, String) {
    let (mut shoot, asked) = partly_failed(tag, false);
    let job = still_developing(&mut shoot);
    shoot.app.raw_after_open.unsettled = true;
    filmstrip::settle_open(&mut shoot.app, true);
    let other = shoot.dir.join("OTHER.nef").to_string_lossy().into_owned();
    std::fs::write(&other, &shoot.dng).unwrap();
    super::dismiss(&mut shoot.app, &shoot.ctx);
    let late = std::mem::take(&mut shoot.app.raw_shelf);
    open_read(&mut shoot.app, &other, &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
    shoot.app.raw_shelf.extend(late);
    (shoot, asked, job, other)
}

fn end_fake_develop(shoot: &mut Shoot, job: photocraft_engine::jobs::JobId) {
    shoot.app.raw_redevelop.retain(|r| r.job != job);
    filmstrip::settle_open(&mut shoot.app, false);
}

/// While D develops, the unrelated dialog's Done and Open are refused with nothing saved, moved or closed, and its
/// Cancel takes neither A's mark nor the raws it does not show.
#[test]
fn an_unrelated_dialog_leaves_a_pending_open_alone() {
    let (mut shoot, asked, job, _) = joined_late("late-cancel");
    assert_eq!(listed(&shoot), json!([]), "A is not of this dialog");
    let state = |shoot: &Shoot| (shoot.app.session.documents().len(), shoot.app.raw_shelf.len(), shoot.app.raw_after_open.marked.len(), shoot.written());
    let before = state(&shoot);
    for commit in [false, true] {
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.as_ref().is_err_and(|e| e.contains("still developing")), "{reply:?}");
        assert_eq!(state(&shoot), before, "Open: {commit}");
    }
    assert!(calls(&asked).is_empty());
    shoot.ui(json!({"cancel": true}));
    assert_eq!(shoot.app.raw_after_open.marked.len(), 1, "A's mark is kept");
    assert_eq!(shoot.app.raw_shelf.len(), before.1 - 1, "only C is closed");
    end_fake_develop(&mut shoot, job);
    assert!(calls(&asked).is_empty());
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
    assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]));
}

/// Once D has ended, the unrelated dialog completes without moving or dropping A's mark, which B's dialog then lists
/// and moves. A develop that lands in between, of no Open, moves nothing either.
#[test]
fn an_unrelated_completion_keeps_a_waiting_mark() {
    for commit in [false, true] {
        let (mut shoot, asked, job, _) = joined_late(&format!("late-{commit}"));
        end_fake_develop(&mut shoot, job);
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "{reply:?}");
        land(&mut shoot);
        filmstrip::settle_open(&mut shoot.app, false);
        assert!(calls(&asked).is_empty(), "Open: {commit}");
        assert_eq!(shoot.app.raw_after_open.marked.len(), 1);
        assert_eq!(dropped_notices(&shoot), 0);
        if shoot.app.raw.is_none() {
            filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        }
        crate::canvas::testing::frame(&mut shoot.app);
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]));
        assert!(shoot.done().is_ok());
        assert_eq!(*asked.lock().unwrap_or_else(PoisonError::into_inner), [shoot.raws[0].clone()]);
    }
}

/// An unrelated automation Open that fails or is cancelled moves nothing and leaves an earlier Open's listed mark: the
/// returning dialog still lists the photo, where it can be unmarked, and moves it at Done.
#[test]
fn a_failed_unrelated_automation_open_keeps_a_waiting_mark() {
    use photocraft_engine::jobs::JobOutcome;
    for (case, outcome) in [("failed", JobOutcome::Failed("injected".to_string())), ("cancelled", JobOutcome::Cancelled)] {
        let (mut shoot, asked, job, other) = joined_late(&format!("late-auto-{case}"));
        end_fake_develop(&mut shoot, job);
        shoot.ui(json!({"set": {"exposure": 0.7}}));
        shoot.app.background_jobs = true;
        shoot.app.automation_input = true;
        assert!(open_now(&mut shoot).is_ok(), "{case}: the unrelated open starts");
        let develop = shoot.app.raw_redevelop.first().map(|r| r.job).expect("its develop is pending");
        end_develop(&mut shoot, develop, outcome);
        land(&mut shoot);
        shoot.app.automation_input = false;
        assert!(calls(&asked).is_empty(), "{case}");
        assert_eq!(shoot.app.raw_after_open.marked.len(), 1, "{case}: the earlier mark stays");
        assert_eq!(dropped_notices(&shoot), 0, "{case}");
        assert!(shoot.app.raw_shelf.iter().any(|h| h.raw.path.as_deref() == Some(other.as_str())), "{case}: it can be tried again");
        super::dismiss(&mut shoot.app, &shoot.ctx);
        let waiting = shoot.app.raw_shelf.iter().position(|h| h.raw.path.as_deref() == Some(shoot.raws[1].as_str())).expect("still waits");
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, waiting).unwrap();
        crate::canvas::testing::frame(&mut shoot.app);
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]), "{case}");
        assert!(shoot.done().is_ok(), "{case}");
        assert_eq!(*asked.lock().unwrap_or_else(PoisonError::into_inner), [shoot.raws[0].clone()], "{case}");
    }
}

/// A develop that is not the dialog's Open (a raw opened without the dialog) and fails while a successful Open's
/// develops are pending is not that Open's failure, whether it ends before them or after them: the marked photos move
/// once everything has ended.
#[test]
fn a_failed_develop_of_another_open_does_not_fail_this_one() {
    use photocraft_engine::jobs::{JobId, JobOutcome};
    for first in [true, false] {
        let (mut shoot, asked) = marked_shoot(&format!("bypass-{first}"));
        shoot.ui(json!({"set": {"contrast": 20}}));
        shoot.app.background_jobs = true;
        assert!(open_now(&mut shoot).is_ok());
        assert!(!shoot.app.raw_redevelop.is_empty() && shoot.app.raw_redevelop.iter().all(|r| r.of_open));
        let bypass = shoot.dir.join("BYPASS.nef").to_string_lossy().into_owned();
        std::fs::write(&bypass, &shoot.dng).unwrap();
        std::fs::write(sidecar_path(&bypass), xmp::save_sidecar(&cr!(exposure: 0.5), None, &Marks::default())).unwrap();
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": false}})).unwrap();
        shoot.app.open_bytes("BYPASS.nef", &shoot.dng).unwrap();
        let index = shoot.app.session.documents().len() - 1;
        super::opened_without_dialog(&mut shoot.app, index, "BYPASS.nef", Some(&bypass), &[photocraft_io::raw::DEVELOPED_NOTE.to_string()]);
        // Held under an id of its own, so that the test decides when it ends.
        let other = JobId(u64::MAX);
        let develop = shoot.app.raw_redevelop.iter_mut().find(|r| r.raw.path.as_deref() == Some(bypass.as_str())).expect("it develops");
        assert!(!develop.of_open);
        develop.job = other;
        if first {
            end_develop(&mut shoot, other, JobOutcome::Failed("injected".to_string()));
            assert!(calls(&asked).is_empty(), "this Open still develops");
        }
        for _ in 0..3000 {
            crate::jobs_ui::tick(&mut shoot.app, &shoot.ctx);
            if !shoot.app.session.has_jobs() && shoot.app.raw_redevelop.iter().all(|r| r.job == other) {
                break;
            }
            assert!(shoot.app.raw_redevelop.iter().all(|r| r.job == other || r.of_open), "a following step is this Open's");
            std::thread::sleep(Duration::from_millis(5));
        }
        if !first {
            assert!(calls(&asked).is_empty(), "nothing moves while any develop runs");
            end_develop(&mut shoot, other, JobOutcome::Failed("injected".to_string()));
        }
        assert!(shoot.app.raw_redevelop.is_empty());
        assert_eq!(calls(&asked), [shoot.raws[0].clone(), shoot.raws[2].clone()].into_iter().collect(), "bypass first: {first}");
        assert!(shoot.app.raw.is_none() && shoot.app.raw_shelf.is_empty(), "bypass first: {first}");
        assert!(shoot.app.raw_after_open.marked.is_empty());
        assert_eq!(dropped_notices(&shoot), 0);
    }
}

/// Leaves the returning review without Done, Open or Cancel, with an unrelated raw waiting.
fn leave_review_for_another_file(shoot: &mut Shoot) {
    let other = shoot.dir.join("OTHER.nef").to_string_lossy().into_owned();
    std::fs::write(&other, &shoot.dng).unwrap();
    super::dismiss(&mut shoot.app, &shoot.ctx);
    shoot.app.raw_shelf.clear();
    open_read(&mut shoot.app, &other, &shoot.dng);
}

/// A mark that goes because its review was left is said so, never dropped unseen.
#[test]
fn a_mark_dropped_for_an_unrelated_dialog_is_reported() {
    let (mut shoot, asked) = partly_failed("unrelated-said", false);
    leave_review_for_another_file(&mut shoot);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert!(calls(&asked).is_empty());
    assert!(shoot.app.raw_after_open.marked.is_empty());
    assert_eq!(dropped_notices(&shoot), 1);
}

/// When none of the failed Open's raws waits for a dialog, other files waiting don't keep the mark out of sight: it
/// is dropped with a notice.
#[test]
fn a_mark_with_no_dialog_to_return_is_reported() {
    let (mut shoot, asked) = partly_failed("no-return", false);
    leave_review_for_another_file(&mut shoot);
    filmstrip::settle_open(&mut shoot.app, true);
    assert_eq!(dropped_notices(&shoot), 1);
    assert!(shoot.app.raw_after_open.marked.is_empty());
    assert!(calls(&asked).is_empty());
}

/// An automation Done or Open of the returning dialog moves nothing, and says that the listed mark is gone. The raw
/// left is put back to unedited, as an automation request is refused for an edit it can't save.
#[test]
fn an_automation_close_of_the_returning_dialog_reports_the_listed_mark() {
    for commit in [true, false] {
        let (mut shoot, asked) = partly_failed(&format!("auto-said-{commit}"), false);
        super::dismiss(&mut shoot.app, &shoot.ctx);
        for held in &mut shoot.app.raw_shelf {
            held.kept = None;
            held.raw.sidecar_saved = None;
            held.raw.sidecar_seen = None;
        }
        for raw in &shoot.raws {
            let _ = std::fs::remove_file(sidecar_path(raw));
        }
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]));
        assert_eq!(dropped_notices(&shoot), 0);
        shoot.app.automation_input = true;
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "Open: {commit}: {reply:?}");
        assert!(calls(&asked).is_empty());
        assert_eq!(dropped_notices(&shoot), 1, "Open: {commit}");
        assert!(told(&shoot, &["IMG_0000.nef", "a control request never moves files"]), "the notice says why, Open: {commit}");
        assert!(!told(&shoot, &["not everything opened"]), "Open: {commit}");
    }
}

/// Owner table: a failed Open keeps every mark. That holds when a control request asked for the Open: the marked
/// photo that opened stays listed in the returning dialog, where the mark can be taken off, and no notice says it was
/// removed. The request saved nothing of that photo, so the Done that closes the list keeps its file and says why.
#[test]
fn a_failed_automation_open_keeps_the_mark_of_the_photo_that_opened() {
    for background in [false, true] {
        // Only the raw that fails is edited, so that it is developed again: a control request takes the edit of a raw
        // it opens to the document, and is refused for any other edit, which it can't save.
        let mut shoot = Shoot::new(&format!("auto-fail-{background}"), "nef", &[Seed::Nothing; 2]);
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
            Ok(())
        }));
        shoot.ui(json!({"set": {"show": 1}}));
        shoot.ui(json!({"set": {"exposure": 0.5}}));
        shoot.ui(json!({"set": {"show": 0}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        shoot.ui(json!({"set": {"select": [1]}}));
        let good = shoot.app.raw_shelf[1].raw.bytes.replace(Arc::new(b"not a raw file".to_vec()));
        shoot.app.background_jobs = background;
        shoot.app.automation_input = true;
        let reply = open_now(&mut shoot);
        assert!(reply.is_ok(), "raw 0 opens: {reply:?}: {}", shoot.app.ui.status);
        land(&mut shoot);
        shoot.app.automation_input = false;
        shoot.app.background_jobs = false;
        assert_eq!(dropped_notices(&shoot), 0, "background: {background}: the mark is not cleared");
        assert_eq!(shoot.app.raw_after_open.marked.len(), 1, "background: {background}");
        shoot.app.raw_shelf.iter_mut().find(|h| h.raw.path.as_deref() == Some(shoot.raws[1].as_str())).unwrap().raw.bytes = good;
        super::dismiss(&mut shoot.app, &shoot.ctx);
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        crate::canvas::testing::frame(&mut shoot.app);
        assert_eq!(listed(&shoot), json!(["IMG_0000.nef"]), "background: {background}: still marked, and shown");
        assert!(calls(&asked).is_empty());
        let reply = shoot.done();
        assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
        assert!(calls(&asked).is_empty(), "background: {background}: its changes were never saved");
        assert!(told(&shoot, &["Kept IMG_0000.nef", "a control request opened it without saving its changes"]), "background: {background}");
        assert!(std::path::Path::new(&shoot.raws[0]).is_file());
    }
}

/// A trash that moves what it is given into a folder beside the shoot, and lists it.
fn moving_trash(shoot: &mut Shoot) -> Arc<Mutex<Vec<String>>> {
    let moved: Arc<Mutex<Vec<String>>> = Arc::default();
    let (log, bin) = (moved.clone(), shoot.dir.join("trash"));
    std::fs::create_dir_all(&bin).unwrap();
    shoot.app.services.trash = Some(Box::new(move |path: &str| {
        let from = std::path::Path::new(path);
        std::fs::rename(from, bin.join(from.file_name().unwrap())).map_err(|e| e.to_string())?;
        log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
        Ok(())
    }));
    moved
}

/// What happens in the folder while raw 0, marked, is moved to the trash.
#[derive(Clone, Copy, Debug)]
enum Meanwhile {
    /// Another raw file takes its name.
    NameTaken,
    /// A raw file under its name in another letter case is there (a volume that tells the cases apart).
    #[cfg(target_os = "linux")]
    OtherCase,
    /// A raw file of another format with its name arrives: `IMG_0000.xmp` may be that one's.
    Sibling,
    /// Another program puts a file of its own in the place of `IMG_0000.xmp`, holding the same.
    Swapped,
    /// Another program writes into `IMG_0000.xmp`, which stays the same file of the same length and time.
    Rewritten,
}

/// The sidecars of a raw that was moved follow it only when they are still its alone: whatever took their place, or may
/// have a claim to them, keeps them. The photo is moved, what stayed is told, and no other request reaches the trash.
#[test]
fn sidecars_that_may_be_another_photos_now_do_not_follow_a_moved_raw() {
    let cases = [
        Meanwhile::NameTaken,
        #[cfg(target_os = "linux")]
        Meanwhile::OtherCase,
        Meanwhile::Sibling,
        Meanwhile::Swapped,
        Meanwhile::Rewritten,
    ];
    for (meanwhile, commit) in cases.into_iter().flat_map(|case| [(case, false), (case, true)]) {
        let case = format!("{meanwhile:?}, Open: {commit}");
        let mut shoot = Shoot::new(&format!("meanwhile-{meanwhile:?}-{commit}"), "nef", &[Seed::Ours, Seed::Ours]);
        shoot.ui(json!({"set": {"show": 0}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        shoot.ui(json!({"set": {"show": 1}}));
        shoot.ui(json!({"set": {"select": []}}));
        let raw = shoot.raws[0].clone();
        let (packet, full) = (sidecar_path(&raw), format!("{raw}.xmp"));
        std::fs::write(&full, FOREIGN).unwrap();
        let before = std::fs::read(&packet).unwrap();
        let requests: Arc<Mutex<Vec<String>>> = Arc::default();
        let (log, dir, target) = (requests.clone(), shoot.dir.clone(), raw.clone());
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
            if path != target {
                std::fs::rename(path, dir.join(format!("moved-{}", crate::file_open::display_name(path)))).unwrap();
                return Ok(());
            }
            std::fs::rename(path, dir.join("moved-photo")).unwrap();
            match meanwhile {
                Meanwhile::NameTaken => std::fs::write(path, b"another photograph").unwrap(),
                #[cfg(target_os = "linux")]
                Meanwhile::OtherCase => std::fs::write(dir.join("IMG_0000.NEF"), b"another photograph").unwrap(),
                Meanwhile::Sibling => std::fs::write(dir.join("IMG_0000.cr2"), b"another photograph").unwrap(),
                Meanwhile::Swapped => {
                    let (packet, put) = (sidecar_path(path), dir.join("put.tmp"));
                    std::fs::copy(&packet, &put).unwrap();
                    std::fs::rename(&put, &packet).unwrap();
                }
                Meanwhile::Rewritten => {
                    let packet = sidecar_path(path);
                    let was = std::fs::metadata(&packet).unwrap();
                    std::fs::write(&packet, vec![b' '; was.len() as usize]).unwrap();
                    std::fs::File::options().write(true).open(&packet).unwrap().set_modified(was.modified().unwrap()).unwrap();
                }
            }
            Ok(())
        }));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "{case}: {reply:?}");
        land(&mut shoot);
        // Only the full-name sidecar is the moved raw's beyond doubt, and only while its name is free.
        let follows = matches!(meanwhile, Meanwhile::Sibling | Meanwhile::Swapped | Meanwhile::Rewritten);
        let expected = if follows { vec![raw.clone(), full.clone()] } else { vec![raw.clone()] };
        assert_eq!(*requests.lock().unwrap(), expected, "{case}");
        assert_eq!(std::path::Path::new(&full).exists(), !follows, "{case}");
        let now = std::fs::read(&packet).unwrap();
        if matches!(meanwhile, Meanwhile::Rewritten) {
            assert!(now.len() == before.len() && now.iter().all(|byte| *byte == b' '), "{case}");
        } else {
            assert_eq!(now, before, "{case}");
        }
        if matches!(meanwhile, Meanwhile::NameTaken) {
            assert_eq!(std::fs::read(&raw).unwrap(), b"another photograph", "{case}");
        }
        assert!(told(&shoot, &["Moved IMG_0000.nef to the trash, but its sidecar IMG_0000.xmp stayed"]), "{case}");
        assert!(shoot.app.ui.status_error, "{case}: {}", shoot.app.ui.status);
    }
}

/// The settings Done has just saved are part of what a sidecar is expected to hold: it follows its raw.
#[test]
fn a_sidecar_done_has_just_written_follows_its_raw() {
    for seed in [Seed::Nothing, Seed::Ours] {
        let had = matches!(seed, Seed::Ours);
        let mut shoot = Shoot::new(&format!("own-write-{had}"), "nef", &[seed]);
        let moved = moving_trash(&mut shoot);
        shoot.ui(json!({"set": {"contrast": 35, "markedForDeletion": true}}));
        let reply = shoot.done();
        assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
        assert_eq!(calls(&moved), [shoot.raws[0].clone(), sidecar_path(&shoot.raws[0])].into_iter().collect(), "had one: {had}");
        assert!(!shoot.app.ui.status_error, "{}", shoot.app.ui.status);
    }
}

/// As in Camera Raw, a marked raw takes its own sidecars to the trash: the one named after it, and the one under its
/// full name that another program keeps. A sidecar that a raw file of another format with the same name may share is
/// left where it is.
#[test]
fn a_marked_raw_takes_its_own_sidecars_to_the_trash_and_never_a_shared_one() {
    for commit in [false, true] {
        let mut shoot = Shoot::new(&format!("own-sidecar-{commit}"), "nef", &[Seed::Ours, Seed::Foreign, Seed::Ours]);
        let moved = moving_trash(&mut shoot);
        let dir = shoot.dir.clone();
        let beside = move |i: usize, name: &str| dir.join(format!("IMG_{i:04}{name}")).to_string_lossy().into_owned();
        // Raw 0 also has another program's sidecar under its full name. Raw 1 has a raw file of another format beside it.
        std::fs::write(beside(0, ".nef.xmp"), "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>").unwrap();
        std::fs::write(beside(1, ".CR2"), b"another raw file").unwrap();
        for i in [0, 1] {
            shoot.ui(json!({"set": {"show": i}}));
            shoot.ui(json!({"set": {"markedForDeletion": true}}));
        }
        shoot.ui(json!({"set": {"show": 2}}));
        shoot.ui(json!({"set": {"select": []}}));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "Open: {commit}: {reply:?}");
        land(&mut shoot);
        let expected: BTreeSet<String> = [shoot.raws[0].clone(), beside(0, ".xmp"), beside(0, ".nef.xmp"), shoot.raws[1].clone()].into_iter().collect();
        assert_eq!(calls(&moved), expected, "Open: {commit}");
        assert_eq!(std::fs::read_to_string(beside(1, ".xmp")).unwrap(), FOREIGN, "Open: {commit}: the shared sidecar stays as it was");
        assert!(std::path::Path::new(&beside(1, ".CR2")).is_file() && std::path::Path::new(&beside(2, ".xmp")).is_file());
        assert!(!shoot.app.ui.status_error, "{}", shoot.app.ui.status);
    }
}

/// Two marked raws of one name leave the sidecar they share, whichever goes first; and a sidecar that does not
/// follow its raw is told of, with the raw moved.
#[test]
fn a_sidecar_two_marked_raws_share_stays_and_one_that_cannot_follow_is_reported() {
    let mut shoot = Shoot::new("shared-sidecar", "nef", &[Seed::Ours, Seed::Ours]);
    let twin = shoot.dir.join("IMG_0000.cr2").to_string_lossy().into_owned();
    std::fs::write(&twin, &shoot.dng).unwrap();
    open_read(&mut shoot.app, &twin, &shoot.dng);
    super::dismiss(&mut shoot.app, &shoot.ctx);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
    let moved = moving_trash(&mut shoot);
    // Raw 1's sidecar is a folder now: it can't go with it.
    let stuck = sidecar_path(&shoot.raws[1]);
    for i in 0..3 {
        shoot.ui(json!({"set": {"show": i}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
    }
    std::fs::remove_file(&stuck).unwrap();
    std::fs::create_dir(&stuck).unwrap();
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert_eq!(calls(&moved), [shoot.raws[0].clone(), shoot.raws[1].clone(), twin].into_iter().collect());
    assert!(std::path::Path::new(&sidecar_path(&shoot.raws[0])).is_file(), "the shared sidecar stays");
    assert!(told(&shoot, &["Moved IMG_0001.nef to the trash, but its sidecar IMG_0001.xmp stayed"]));
}

/// A DNG is not given `IMG.xmp` while `IMG.NEF` is beside it: it opens without the NEF's settings, and moving it to
/// the trash leaves the NEF's sidecar.
#[test]
fn a_dng_neither_reads_nor_takes_the_sidecar_of_a_nef_of_its_name() {
    let mut shoot = Shoot::new("dng-beside-nef", "nef", &[Seed::Ours]);
    let dng = shoot.dir.join("IMG_0000.dng").to_string_lossy().into_owned();
    std::fs::write(&dng, &shoot.dng).unwrap();
    open_read(&mut shoot.app, &dng, &shoot.dng);
    super::dismiss(&mut shoot.app, &shoot.ctx);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
    let seen: Vec<bool> = shoot.app.raw_shelf.iter().map(|h| h.raw.sidecar_seen.is_some()).collect();
    assert_eq!(seen, [true, false], "the NEF has the sidecar, the DNG none");
    let moved = moving_trash(&mut shoot);
    shoot.ui(json!({"set": {"show": 1}}));
    assert_eq!(shown(&shoot.app).exposure, 0.0, "the DNG is not developed with the NEF's settings");
    shoot.ui(json!({"set": {"markedForDeletion": true}}));
    let before = stamp(&sidecar_path(&shoot.raws[0]));
    let reply = shoot.done();
    assert!(reply.as_ref().is_ok_and(|r| r["done"] == true), "{reply:?}");
    assert_eq!(calls(&moved), [dng].into_iter().collect());
    assert_eq!(stamp(&sidecar_path(&shoot.raws[0])), before);
}

/// F4: with Auto on, going back to the plain defaults is a choice of the user's: it is saved, marked for deletion or
/// not, selected or not, and the photo reopens with it. An untouched Auto photo stays apart.
#[test]
fn plain_defaults_chosen_over_auto_are_kept() {
    for (commit, marked) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("Open: {commit}, marked: {marked}");
        // Raw 0 is shown, raw 1 is not selected: both go back to the defaults. Raw 2 keeps Auto.
        let mut shoot = Shoot::new(&format!("plain-{commit}-{marked}"), "nef", &[Seed::Nothing; 3]);
        shoot.ui(json!({"cancel": true}));
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.applyAutoTone": true, "rawDefaults.writeXmpSidecars": false}})).unwrap();
        for raw in &shoot.raws {
            open_read(&mut shoot.app, raw, &shoot.dng);
        }
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        // The fake trash keeps the files, so that they can be opened again. It lists the photos, not their sidecars.
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            if !path.ends_with(".xmp") {
                log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
            }
            Ok(())
        }));
        let plain = serde_json::to_value(CameraRaw::default()).unwrap();
        for i in [1, 0] {
            shoot.ui(json!({"set": {"show": i}}));
            let auto = serde_json::to_value(shown(&shoot.app)).unwrap();
            assert_ne!(auto, plain, "Auto changes this picture");
            for (key, value) in plain.as_object().unwrap() {
                if auto.get(key) != Some(value) {
                    shoot.ui(json!({"set": {key.as_str(): value}}));
                }
            }
            assert!(shown(&shoot.app).is_identity());
            if marked {
                shoot.ui(json!({"set": {"markedForDeletion": true}}));
            }
        }
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_ok(), "{case}: {reply:?}");
        assert_eq!(calls(&asked).len(), if marked { 2 } else { 0 }, "{case}");
        for i in [0, 1] {
            assert_eq!(shoot.settings_on_disk(i).map(|s| s.is_identity()), Some(true), "{case}: raw {i}");
            age(&sidecar_path(&shoot.raws[i]));
        }
        // Untouched Auto is told apart: an Open writes nothing for it, a Done keeps Auto's own settings.
        assert_eq!(shoot.settings_on_disk(2).map(|s| s.is_identity()), (!commit).then_some(false), "{case}: untouched Auto");
        // Raw 2 aside: a Done keeps Auto's settings in a new sidecar, as it did before.
        let saved: Vec<Stamp> = shoot.raws[..2].iter().map(|p| stamp(&sidecar_path(p))).collect();
        for raw in &shoot.raws {
            open_read(&mut shoot.app, raw, &shoot.dng);
        }
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        for (i, identity) in [(1, true), (2, false), (0, true)] {
            shoot.ui(json!({"set": {"show": i}}));
            assert_eq!(shown(&shoot.app).is_identity(), identity, "{case}: raw {i} reopened");
        }
        let reply = shoot.done();
        assert!(reply.is_ok(), "{case}: {reply:?}");
        assert_eq!(shoot.raws[..2].iter().map(|p| stamp(&sidecar_path(p))).collect::<Vec<_>>(), saved, "{case}: no second write");
    }
}

/// The delete marks of the filmstrip's tiles.
fn tile_marks(shoot: &Shoot) -> Vec<bool> {
    shoot.app.raw_shelf.iter().map(|h| h.raw.trash).collect()
}

/// How many notices say that raw 0 had a delete mark that was not applied.
fn not_applied_notices(shoot: &Shoot) -> usize {
    let said = |(title, lines, _): &(String, Vec<String>, crate::notices::Tone)| {
        let text = format!("{title} {}", lines.join(" "));
        text.contains("delete mark that was not applied") && text.to_lowercase().contains("img_0000.nef")
    };
    crate::notices::shown(&shoot.app, &shoot.ctx).iter().filter(|n| said(n)).count()
}

/// How many notices say only that an earlier mark may have been for raw 0.
fn uncertain_notices(shoot: &Shoot) -> usize {
    let said = |(title, lines, _): &(String, Vec<String>, crate::notices::Tone)| {
        let text = format!("{title} {}", lines.join(" ")).to_lowercase();
        text.contains("img_0000.nef: it is not known whether") && !text.contains("mark it again")
    };
    crate::notices::shown(&shoot.app, &shoot.ctx).iter().filter(|n| said(n)).count()
}

/// F6: a human's mark that an automation retry, or a failure with no dialog to return, can't act on moves nothing and
/// does not come back: the user is told when the file is opened again, and a Done without a new mark moves nothing.
#[test]
fn a_mark_that_was_not_applied_is_told_of_and_never_armed_again() {
    for automation in [true, false] {
        let (mut shoot, asked) = partly_failed(&format!("set-aside-{automation}"), false);
        if automation {
            super::dismiss(&mut shoot.app, &shoot.ctx);
            for held in &mut shoot.app.raw_shelf {
                held.kept = None;
                held.raw.sidecar_saved = None;
                held.raw.sidecar_seen = None;
            }
            for raw in &shoot.raws {
                let _ = std::fs::remove_file(sidecar_path(raw));
            }
            filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
            shoot.app.automation_input = true;
            let reply = open_now(&mut shoot);
            assert!(reply.is_ok(), "{reply:?}");
            shoot.app.automation_input = false;
        } else {
            leave_review_for_another_file(&mut shoot);
            filmstrip::settle_open(&mut shoot.app, true);
            shoot.app.raw_shelf.clear();
        }
        assert!(calls(&asked).is_empty(), "automation: {automation}");
        assert!(shoot.app.raw_after_open.marked.is_empty());
        super::dismiss(&mut shoot.app, &shoot.ctx);
        shoot.app.raw_shelf.clear();
        open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
        assert_eq!(tile_marks(&shoot), [false], "automation: {automation}");
        assert_eq!(not_applied_notices(&shoot), 1, "automation: {automation}");
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        let reply = shoot.done();
        assert!(reply.is_ok(), "{reply:?}");
        assert!(calls(&asked).is_empty(), "automation: {automation}");
    }
}

/// F6: a marked file whose new open has not reached the filmstrip is not moved, and the user is told when it does.
#[test]
fn a_marked_file_still_loading_again_is_not_moved() {
    let (mut shoot, asked) = shoot_with_trash("still-loading", "nef", &[0], &[], None);
    shoot.app.jobs.opens.push(crate::jobs_ui::OpenTab {
        job: photocraft_engine::jobs::JobId(u64::MAX),
        name: "IMG_0000.nef".into(),
        path: Some(shoot.raws[0].clone()),
        error_source: None,
        slot: None,
        order: None,
    });
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert!(calls(&asked).is_empty());
    shoot.app.jobs.opens.clear();
    open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
    assert_eq!(tile_marks(&shoot), [false]);
    assert_eq!(not_applied_notices(&shoot), 1);
}

/// F6: Windows paths ignore case. A delayed reopen under another spelling keeps the file and gets the notice, with the
/// Camera Raw dialog or without it.
#[cfg(windows)]
#[test]
fn a_delayed_reopen_under_another_case_is_told_of_the_mark() {
    for dialog in [true, false] {
        let (mut shoot, asked) = shoot_with_trash(&format!("other-case-{dialog}"), "nef", &[0], &[], None);
        let other = shoot.raws[0].to_uppercase();
        assert_ne!(other, shoot.raws[0]);
        shoot.app.jobs.opens.push(crate::jobs_ui::OpenTab {
            job: photocraft_engine::jobs::JobId(u64::MAX),
            name: "IMG_0000.nef".into(),
            path: Some(other.clone()),
            error_source: None,
            slot: None,
            order: None,
        });
        let reply = shoot.done();
        assert!(reply.is_ok(), "{reply:?}");
        assert!(calls(&asked).is_empty(), "dialog: {dialog}");
        shoot.app.jobs.opens.clear();
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": dialog}})).unwrap();
        open_read(&mut shoot.app, &other, &shoot.dng);
        assert_eq!(tile_marks(&shoot), if dialog { vec![false] } else { Vec::new() });
        assert_eq!(not_applied_notices(&shoot), 1, "dialog: {dialog}");
    }
}

/// A marked file loading again under another name of the same file (a hard link) is kept, and told of the mark when
/// that name arrives, with the Camera Raw dialog or without it.
#[test]
fn a_marked_file_loading_again_under_another_name_is_told_of_the_mark() {
    for dialog in [true, false] {
        let (mut shoot, asked) = shoot_with_trash(&format!("linked-loading-{dialog}"), "nef", &[0], &[], None);
        std::fs::create_dir(shoot.dir.join("linked")).unwrap();
        let other = shoot.dir.join("linked").join("IMG_0000.nef").to_string_lossy().into_owned();
        std::fs::hard_link(&shoot.raws[0], &other).unwrap();
        shoot.app.jobs.opens.push(crate::jobs_ui::OpenTab {
            job: photocraft_engine::jobs::JobId(u64::MAX),
            name: "IMG_0000.nef".into(),
            path: Some(other.clone()),
            error_source: None,
            slot: None,
            order: None,
        });
        let reply = shoot.done();
        assert!(reply.is_ok(), "{reply:?}");
        assert!(calls(&asked).is_empty(), "dialog: {dialog}");
        shoot.app.jobs.opens.clear();
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openInCameraRaw": dialog}})).unwrap();
        open_read(&mut shoot.app, &other, &shoot.dng);
        assert_eq!(not_applied_notices(&shoot), 1, "dialog: {dialog}");
    }
}

/// A dropped mark is told of when the same file arrives under another name, also after its times changed.
#[test]
fn a_dropped_mark_follows_the_file_to_another_name() {
    let (mut shoot, _) = shoot_with_trash("linked-notice", "nef", &[0], &[], None);
    let marked = shoot.app.raw_shelf[0].raw.clone();
    filmstrip::report_dropped_marks(&mut shoot.app, vec![marked], filmstrip::Dropped::OpenFailed);
    std::fs::create_dir(shoot.dir.join("linked")).unwrap();
    let other = shoot.dir.join("linked").join("IMG_0000.nef").to_string_lossy().into_owned();
    std::fs::hard_link(&shoot.raws[0], &other).unwrap();
    std::fs::File::options().write(true).open(&other).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(1_100_000_000)).unwrap();
    super::dismiss(&mut shoot.app, &shoot.ctx);
    shoot.app.raw_shelf.clear();
    open_read(&mut shoot.app, &other, &shoot.dng);
    assert_eq!(not_applied_notices(&shoot), 1);
}

/// A mark is the file's, not the path's: a file put where the marked one was is not told of it, nor replaces its entry.
#[test]
fn a_file_put_at_a_marked_files_path_does_not_take_its_mark() {
    let (mut shoot, _) = shoot_with_trash("swapped-notice", "nef", &[0], &[], None);
    let marked = shoot.app.raw_shelf[0].raw.clone();
    filmstrip::report_dropped_marks(&mut shoot.app, vec![marked], filmstrip::Dropped::OpenFailed);
    std::fs::create_dir(shoot.dir.join("renamed")).unwrap();
    let renamed = shoot.dir.join("renamed").join("IMG_0000.nef").to_string_lossy().into_owned();
    std::fs::rename(&shoot.raws[0], &renamed).unwrap();
    std::fs::write(&shoot.raws[0], &shoot.dng).unwrap();
    super::dismiss(&mut shoot.app, &shoot.ctx);
    shoot.app.raw_shelf.clear();
    open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
    assert_eq!(not_applied_notices(&shoot), 0, "B was never marked");
    let other = shoot.app.raw_shelf[0].raw.clone();
    filmstrip::report_dropped_marks(&mut shoot.app, vec![other], filmstrip::Dropped::OpenFailed);
    assert_eq!(shoot.app.raw_set_aside.len(), 2, "one path, two files");
    shoot.app.raw_set_aside.pop();
    open_read(&mut shoot.app, &renamed, &shoot.dng);
    assert_eq!(not_applied_notices(&shoot), 1);
    assert!(tile_marks(&shoot).iter().all(|marked| !marked));
}

/// A file that can't be identified as it is opened does not use up the mark of a known one, set aside or still owed: the
/// marked file is told of it when it is opened. The unidentified one gets no notice that names it as the marked file.
#[test]
fn an_unidentified_file_does_not_use_up_a_known_mark() {
    for owed in [false, true] {
        let (mut shoot, asked) = shoot_with_trash(&format!("unidentified-notice-{owed}"), "nef", &[0], &[], None);
        let marked = shoot.app.raw_shelf[0].raw.clone();
        if owed {
            shoot.app.raw_after_open.marked.push(marked.clone());
        } else {
            filmstrip::report_dropped_marks(&mut shoot.app, vec![marked.clone()], filmstrip::Dropped::OpenFailed);
        }
        // Windows: an identity that lacks the file's number identifies nothing, and a mark of such a file, set aside at
        // the same path, does not replace the known one.
        #[cfg(windows)]
        {
            let unknown = photocraft_io::FileIdentity { windows_file_id: None, ..marked.file.clone().unwrap() };
            filmstrip::tell_of_mark(&mut shoot.app, photocraft_doc::DocId(u64::MAX), "IMG_0000.nef", Some(&shoot.raws[0]), Some(&unknown));
            assert_eq!((not_applied_notices(&shoot), uncertain_notices(&shoot)), (0, 1), "owed: {owed}");
            assert_eq!(shoot.app.raw_set_aside.len(), 1, "owed: {owed}: the known mark is kept");
            assert!(shoot.app.raw_after_open.marked.is_empty());
            for file in [Some(unknown), None] {
                let mut other = marked.clone();
                other.file = file;
                filmstrip::report_dropped_marks(&mut shoot.app, vec![other], filmstrip::Dropped::OpenFailed);
            }
            let known: Vec<bool> = shoot.app.raw_set_aside.iter().map(|(_, f)| *f == marked.file).collect();
            assert_eq!(known, [true, false], "owed: {owed}: one known entry and one unidentified");
        }
        std::fs::create_dir(shoot.dir.join("renamed")).unwrap();
        let renamed = shoot.dir.join("renamed").join("IMG_0000.nef").to_string_lossy().into_owned();
        std::fs::rename(&shoot.raws[0], &renamed).unwrap();
        super::dismiss(&mut shoot.app, &shoot.ctx);
        shoot.app.raw_shelf.clear();
        shoot.app.open_file(&shoot.raws[0], &shoot.dng).unwrap();
        assert!(shoot.app.raw_after_open.marked.is_empty(), "owed: {owed}: nothing is left to move");
        assert_eq!(shoot.app.raw_set_aside.len(), 1, "owed: {owed}");
        assert_eq!(not_applied_notices(&shoot), 0, "owed: {owed}: not known to be the marked file");
        assert!(uncertain_notices(&shoot) >= 1, "owed: {owed}");
        open_read(&mut shoot.app, &renamed, &shoot.dng);
        assert!(shoot.app.raw_set_aside.is_empty(), "owed: {owed}: told of");
        assert_eq!(not_applied_notices(&shoot), 1, "owed: {owed}: the identified original");
        assert!(tile_marks(&shoot).iter().all(|marked| !marked));
        assert!(shoot.app.raw_after_open.marked.is_empty());
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        let reply = shoot.done();
        assert!(reply.is_ok(), "owed: {owed}: {reply:?}");
        assert!(calls(&asked).is_empty());
    }
}

/// A file still loading under another spelling that can't be identified may be the marked one: nothing is moved.
#[test]
fn a_marked_file_is_kept_while_an_unidentified_spelling_is_loading() {
    let (mut shoot, asked) = shoot_with_trash("unidentified-loading", "nef", &[0], &[], None);
    shoot.app.jobs.opens.push(crate::jobs_ui::OpenTab {
        job: photocraft_engine::jobs::JobId(u64::MAX),
        name: "IMG_0000.nef".into(),
        path: Some(shoot.dir.join("unknown").join("IMG_0000.nef").to_string_lossy().into_owned()),
        error_source: None,
        slot: None,
        order: None,
    });
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert!(calls(&asked).is_empty(), "{}", shoot.app.ui.status);
}

/// F6: a marked file opened again and handed to the editor before the old develop lands is not moved by the old job,
/// and the new dialog tells of the mark without carrying it.
#[test]
fn a_reopened_file_handed_to_the_editor_is_not_moved_by_the_old_job() {
    let (mut shoot, asked) = shoot_with_trash("handed-over", "nef", &[0], &[], None);
    shoot.app.background_jobs = true;
    assert!(open_now(&mut shoot).is_ok());
    assert!(!shoot.app.raw_redevelop.is_empty(), "the develop has not landed");
    shoot.app.background_jobs = false;
    shoot.app.raw_shelf.clear();
    open_read(&mut shoot.app, &shoot.raws[0], &shoot.dng);
    assert_eq!(tile_marks(&shoot), [false]);
    assert_eq!(not_applied_notices(&shoot), 1);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    // The new dialog completes only once the old develop has ended.
    assert!(open_now(&mut shoot).is_err_and(|e| e.contains("still developing")));
    land(&mut shoot);
    let reply = open_now(&mut shoot);
    assert!(reply.is_ok(), "{reply:?}");
    land(&mut shoot);
    assert!(calls(&asked).is_empty(), "{}", shoot.app.ui.status);
}

/// F4: under "ignore sidecars" an edit of a raw that is not selected refuses Open, so Done does not advise it.
/// Under "ignore sidecars" no edit of a raw file can be saved, so neither Done nor Open accepts one, and Done does not
/// advise Open.
#[test]
fn the_ignore_sidecars_notice_does_not_advise_an_open_that_would_be_refused() {
    let mut shoot = Shoot::new("advice-ignored", "nef", &[Seed::Nothing; 2]);
    shoot.app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true}})).unwrap();
    shoot.ui(json!({"set": {"show": 1}}));
    shoot.ui(json!({"set": {"contrast": CONTRAST}}));
    shoot.ui(json!({"set": {"show": 0}}));
    for select in [json!([]), json!([1])] {
        shoot.ui(json!({"set": {"select": select}}));
        let refused = shoot.done().unwrap_err();
        assert!(refused.contains("Undo them or choose Cancel"), "{refused}");
        assert!(open_now(&mut shoot).is_err());
        assert!(shoot.app.raw.is_some() && shoot.written().is_empty());
    }
}

/// A selected raw whose sidecar is skipped is not opened with an edit no file would keep: Open is refused before
/// anything opens, and the dialog keeps the edit. With sidecars read again the same Open saves and opens it.
#[test]
fn a_selected_edit_that_cannot_be_saved_refuses_open() {
    let mut shoot = Shoot::new("skipped-selected", "nef", &[Seed::Nothing; 2]);
    shoot.app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true}})).unwrap();
    shoot.ui(json!({"set": {"select": [1]}}));
    shoot.ui(json!({"set": {"exposure": 1.0}}));
    let documents = shoot.app.session.documents().len();
    let pictures: Vec<_> = shoot.raws.iter().map(|path| pixels(&shoot.app, path)).collect();
    let refused = open_now(&mut shoot).unwrap_err();
    assert!(refused.contains("IMG_0001.nef"), "{refused}");
    assert!(shoot.app.raw.is_some() && shoot.written().is_empty());
    assert_eq!(shoot.app.session.documents().len(), documents);
    assert_eq!(pictures, shoot.raws.iter().map(|path| pixels(&shoot.app, path)).collect::<Vec<_>>(), "nothing is developed");
    shoot.app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": false}})).unwrap();
    assert!(open_now(&mut shoot).is_ok());
    assert_eq!(shoot.settings_on_disk(1).map(|s| s.exposure), Some(1.0));
}

/// F4: a demosaic choice lives only in the document an Open develops: a Done, or an Open that leaves the raw out, is
/// refused instead of losing it.
#[test]
fn an_unmarked_demosaic_choice_is_not_lost() {
    for commit in [true, false] {
        let mut shoot = Shoot::new(&format!("demosaic-unmarked-{commit}"), "nef", &[Seed::Nothing; 2]);
        shoot.ui(json!({"set": {"show": 1}}));
        menu(&mut shoot.app, &shoot.ctx, "filter.cameraRaw", &json!({"ui": {"demosaic": "bilinear"}})).unwrap().unwrap();
        for _ in 0..3 {
            crate::canvas::testing::frame(&mut shoot.app);
        }
        shoot.ui(json!({"set": {"show": 0}}));
        shoot.ui(json!({"set": {"select": []}}));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        assert!(reply.is_err() && shoot.app.raw.is_some(), "Open: {commit}: {reply:?}");
        let said = shoot.app.ui.status.clone();
        assert!(shoot.app.ui.status_error && said.contains("IMG_0001.nef"), "{said}");
        assert!(said.contains("demosaic method") && !said.contains("could not be saved"), "the reason is named: {said}");
    }
}

/// Under "ignore sidecars" Open takes a demosaic choice, which no sidecar keeps, so Done advises it.
#[test]
fn done_advises_open_for_a_demosaic_choice_with_sidecars_ignored() {
    let mut shoot = Shoot::new("demosaic-ignored", "nef", &[Seed::Nothing]);
    shoot.app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true}})).unwrap();
    menu(&mut shoot.app, &shoot.ctx, "filter.cameraRaw", &json!({"ui": {"demosaic": "bilinear"}})).unwrap().unwrap();
    let refused = shoot.done().unwrap_err();
    assert!(refused.contains("Choose Open"), "{refused}");
    assert!(open_now(&mut shoot).is_ok() && shoot.app.raw.is_none());
}

/// The demosaic choice of a raw that opens needs no sidecar: its document is developed with it.
#[test]
fn a_demosaic_choice_of_a_dng_opens() {
    let mut shoot = Shoot::new("demosaic-dng", "dng", &[Seed::Nothing]);
    menu(&mut shoot.app, &shoot.ctx, "filter.cameraRaw", &json!({"ui": {"demosaic": "bilinear"}})).unwrap().unwrap();
    let reply = open_now(&mut shoot).unwrap();
    assert_eq!(reply["redeveloped"], json!(true), "{reply}");
    assert!(shoot.written().is_empty() && shoot.app.raw.is_none());
}

/// A second photo that can't be saved keeps the dialog open after the first one was.
fn beside_an_unsaved_dng(tag: &str, seed: Seed) -> Shoot {
    let mut shoot = Shoot::new(tag, "nef", &[seed]);
    shoot.app.services.sidecar_backups = Some(shoot.dir.join("backups"));
    let other = shoot.dir.join("other.dng").to_string_lossy().into_owned();
    std::fs::write(&other, &shoot.dng).unwrap();
    open_read(&mut shoot.app, &other, &shoot.dng);
    super::dismiss(&mut shoot.app, &shoot.ctx);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    shoot.ui(json!({"set": {"show": 1}}));
    shoot.ui(json!({"set": {"exposure": 1.0}}));
    shoot.ui(json!({"set": {"show": 0}}));
    shoot
}

/// The user's value is in the file already, in another program's digits (`20`, not `+20`): the file is not written, and
/// the next value the user chooses is not refused as a change of the other program's.
#[test]
fn a_value_another_program_gave_in_other_digits_can_be_changed_again() {
    let mut shoot = beside_an_unsaved_dng("held-digits", Seed::Foreign);
    let path = sidecar_path(&shoot.raws[0]);
    shoot.ui(json!({"set": {"contrast": 20.0}}));
    let theirs = FOREIGN.replace("crs:Exposure2012", "crs:Contrast2012=\"20\" crs:HasSettings=\"True\" crs:Exposure2012");
    std::fs::write(&path, &theirs).unwrap();
    assert!(shoot.done().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs, "it holds the value");
    shoot.ui(json!({"set": {"contrast": 30.0}}));
    assert!(shoot.done().is_err());
    assert_eq!(shoot.settings_on_disk(0).map(|s| s.contrast), Some(30.0), "{}", shoot.app.ui.status);
}

/// The user's value is in the file already, put there by another program: going back from it is written.
#[test]
fn a_value_going_back_from_what_another_program_gave_too_is_saved() {
    let mut shoot = beside_an_unsaved_dng("held", Seed::Foreign);
    let path = sidecar_path(&shoot.raws[0]);
    shoot.ui(json!({"set": {"exposure": 1.0}}));
    std::fs::write(&path, FOREIGN.replace("+0.50", "+1.00")).unwrap();
    assert!(shoot.done().is_err());
    shoot.ui(json!({"set": {"exposure": 0.5}}));
    assert!(shoot.done().is_err());
    assert_eq!(shoot.settings_on_disk(0).map(|s| s.exposure), Some(0.5));
}

/// A sidecar made after the photo opened takes one change, then another of the same setting: only what someone else
/// did in between is a conflict.
#[test]
fn a_sidecar_made_after_opening_takes_the_same_setting_twice() {
    let mut shoot = beside_an_unsaved_dng("appeared", Seed::Nothing);
    let path = sidecar_path(&shoot.raws[0]);
    std::fs::write(&path, FOREIGN.replace("crs:Exposure2012", "crs:Clarity2012")).unwrap();
    for contrast in [20.0, 30.0] {
        shoot.ui(json!({"set": {"contrast": contrast}}));
        assert!(shoot.done().is_err());
        assert_eq!(shoot.settings_on_disk(0).map(|s| s.contrast), Some(contrast), "{}", shoot.app.ui.status);
    }
    let theirs = std::fs::read_to_string(&path).unwrap().replace("+30", "+5");
    std::fs::write(&path, &theirs).unwrap();
    shoot.ui(json!({"set": {"contrast": 40.0}}));
    assert!(shoot.done().is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs, "their contrast stays");
}

/// The new sidecar is there although its save reported a failure: going back to the start is written over it.
#[test]
fn a_new_sidecar_published_by_a_failed_save_can_be_changed_back() {
    let mut shoot = Shoot::new("published", "nef", &[Seed::Nothing]);
    shoot.app.services.sidecar_backups = Some(shoot.dir.join("backups"));
    shoot.app.services.write_new = Some(Box::new(|path: &str, bytes: &[u8]| {
        std::fs::write(path, bytes).unwrap();
        Err("the folder could not be flushed".to_string())
    }));
    shoot.ui(json!({"set": {"contrast": CONTRAST}}));
    assert!(shoot.done().is_err());
    assert_eq!(shoot.settings_on_disk(0).map(|s| s.contrast), Some(CONTRAST));
    shoot.ui(json!({"set": {"contrast": 0.0}}));
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    assert_eq!(shoot.settings_on_disk(0).map(|s| s.contrast), Some(0.0));
}

/// Sets every setting of the shown photo back to the plain defaults, as the user can.
fn choose_defaults(shoot: &mut Shoot) {
    let off = serde_json::to_value(CameraRaw::default()).unwrap();
    let now = serde_json::to_value(shown(&shoot.app)).unwrap();
    let changed: serde_json::Map<String, Value> = off
        .as_object()
        .unwrap()
        .iter()
        .filter(|(name, value)| now.get(name.as_str()) != Some(value))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    shoot.ui(json!({"set": changed}));
    assert!(shown(&shoot.app).is_identity());
}

/// Beside a sidecar without settings, taking Auto back to the plain defaults is the user's choice and is kept.
#[test]
fn defaults_chosen_over_auto_are_kept_in_a_sidecar_without_settings() {
    const PLACED: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" photoshop:City="Porto"/></rdf:RDF></x:xmpmeta>"#;
    let (mut shoot, raw) = auto_shoot("auto-to-defaults", json!({"rawDefaults.applyAutoTone": true}));
    shoot.app.services.sidecar_backups = Some(shoot.dir.join("backups"));
    std::fs::write(sidecar_path(&raw), PLACED).unwrap();
    choose_defaults(&mut shoot);
    let reply = shoot.done();
    assert!(reply.is_ok(), "{reply:?}");
    open_read(&mut shoot.app, &raw, &shoot.dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    assert!(shown(&shoot.app).is_identity(), "Auto is not applied again");
}

/// The dialog returns for the photo left out of an Open whose conversion failed, or whose Camera Raw step was cancelled
/// in the background: its Done does not move the original of the incomplete document either.
#[test]
fn a_later_done_keeps_the_original_of_an_incomplete_open() {
    for background in [false, true] {
        let mut shoot = Shoot::new(&format!("unconverted-done-{background}"), "nef", &[Seed::Nothing; 2]);
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
            Ok(())
        }));
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openAsSmartObject": true}})).unwrap();
        shoot.ui(json!({"set": {"select": []}}));
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        if background {
            shoot.ui(json!({"set": {"contrast": 20.0}}));
        }
        let document = shoot.app.raw_shelf[0].raw.document;
        shoot.app.background_jobs = background;
        if !background {
            // No layer to make a Smart Object of.
            shoot.app.session.document_mut(document).unwrap().set_active_layer(None);
        }
        open_now(&mut shoot).unwrap();
        if background {
            let step = shoot.app.raw_redevelop.first().expect("the Camera Raw step runs in the background").job;
            assert!(shoot.app.session.cancel_job(step));
            land(&mut shoot);
        }
        for _ in 0..3 {
            crate::canvas::testing::frame(&mut shoot.app);
        }
        assert!(shoot.app.raw.is_some(), "{background}: the dialog returns for the other photo");
        assert!(filmstrip::carried(&shoot.app).is_empty() && told(&shoot, &["Kept IMG_0000.nef", "delete mark was removed"]), "{background}");
        let reply = shoot.done().unwrap();
        assert!(calls(&asked).is_empty() && reply["trashed"] == json!([]), "{background}: {reply}");
    }
}

/// The original of a photo whose conversion to the RAW Defaults failed is the only complete one: it stays.
#[test]
fn an_open_whose_conversion_failed_moves_nothing() {
    for fails in [true, false] {
        let mut shoot = Shoot::new(&format!("unconverted-{fails}"), "nef", &[Seed::Nothing]);
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        shoot.app.services.trash = Some(Box::new(move |path: &str| {
            log.lock().unwrap_or_else(PoisonError::into_inner).push(path.to_string());
            Ok(())
        }));
        shoot.app.run("prefs.set", json!({"values": {"rawDefaults.openAsSmartObject": true}})).unwrap();
        shoot.ui(json!({"set": {"markedForDeletion": true}}));
        if fails {
            // No layer to make a Smart Object of.
            let document = shoot.app.raw_shelf[0].raw.document;
            shoot.app.session.document_mut(document).unwrap().set_active_layer(None);
        }
        let reply = open_now(&mut shoot).unwrap();
        assert_eq!(reply["conversionFailed"] == json!(true), fails, "{reply}");
        assert_eq!(calls(&asked).is_empty(), fails, "{:?}", calls(&asked));
    }
}

/// A control request settles nothing, so it does not open a photo whose sidecar may be half a version.
#[test]
fn a_control_request_does_not_open_a_photo_with_an_unsettled_sidecar() {
    let mut shoot = Shoot::new("control-unsettled", "nef", &[Seed::Ours]);
    let sidecar = sidecar_path(&shoot.raws[0]);
    interrupt(&mut shoot, &sidecar);
    shoot.app.automation_input = true;
    assert!(open_now(&mut shoot).is_err() && shoot.app.raw.is_some() && shoot.app.raw_redevelop.is_empty());
    assert!(told(&shoot, &["Could not read IMG_0000.xmp", "not settled"]));
}

/// The defaults chosen over Auto go into a sidecar another program made since, but not when the raw beside it is another
/// photograph by then, even one that the file's length and times don't tell.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn defaults_chosen_over_auto_are_not_written_beside_another_photograph() {
    const RATED: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/></rdf:RDF></x:xmpmeta>"#;
    let mut c = Clauses::default();
    for commit in [false, true] {
        for raw_is in ["the same", "rewritten", "replaced"] {
            let case = format!("Open: {commit}, the raw is {raw_is}");
            let tag = format!("auto-to-defaults-{commit}-{}", raw_is.replace(' ', "-"));
            let (mut shoot, raw) = auto_shoot(&tag, json!({"rawDefaults.applyAutoTone": true, "rawDefaults.writeXmpSidecars": false}));
            shoot.app.services.sidecar_backups = Some(shoot.dir.join("backups"));
            choose_defaults(&mut shoot);
            std::fs::write(sidecar_path(&raw), RATED).unwrap();
            match raw_is {
                // Other bytes of the same length, and the modification time put back.
                "rewritten" => {
                    let before = std::fs::metadata(&raw).unwrap();
                    std::fs::write(&raw, vec![7; before.len() as usize]).unwrap();
                    std::fs::File::options().write(true).open(&raw).unwrap().set_modified(before.modified().unwrap()).unwrap();
                }
                "replaced" => {
                    let put = shoot.dir.join("other.tmp");
                    std::fs::write(&put, b"another photograph").unwrap();
                    std::fs::rename(&put, &raw).unwrap();
                }
                _ => {}
            }
            let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
            let kept = std::fs::read_to_string(sidecar_path(&raw)).unwrap() == RATED;
            if raw_is == "the same" {
                c.check(reply.is_ok() && !kept, "the user's choice is saved beside its photo", format!("{case}: {reply:?}"));
                continue;
            }
            c.check(kept, "nothing is written beside another photograph", &case);
            c.check(reply.is_err() && shoot.app.raw.is_some(), "the choice stays in the dialog", format!("{case}: {reply:?}"));
            let told = shoot.app.ui.notices.iter().any(|n| n.title.contains("the file has changed since it was opened"));
            c.check(told, "a notice says why", &case);
        }
    }
    c.finish();
}

/// Puts another photograph where `raw` is, "replaced" by another file or "rewritten" in place with its length and
/// modification time as they were. The closure it gives puts the photo that was opened back.
#[cfg(not(target_arch = "wasm32"))]
fn put_another_photograph(shoot: &Shoot, raw: &str, how: &str) -> impl FnOnce() + use<> {
    let (raw, aside, replaced) = (raw.to_string(), shoot.dir.join("the-opened-one.tmp"), how == "replaced");
    let rewrite = |raw: &str, bytes: &[u8]| {
        let modified = std::fs::metadata(raw).unwrap().modified().unwrap();
        std::fs::write(raw, bytes).unwrap();
        std::fs::File::options().write(true).open(raw).unwrap().set_modified(modified).unwrap();
    };
    let opened = std::fs::read(&raw).unwrap();
    if replaced {
        std::fs::rename(&raw, &aside).unwrap();
        std::fs::write(&raw, b"another photograph").unwrap();
    } else {
        rewrite(&raw, &vec![7; opened.len()]);
    }
    move || {
        if replaced {
            std::fs::remove_file(&raw).unwrap();
            std::fs::rename(&aside, &raw).unwrap();
        } else {
            rewrite(&raw, &opened);
        }
    }
}

/// Defaults chosen over Auto where another photograph took the raw's place are refused and stay pending, and the next
/// Done or Open saves them once the photo that was opened is back. `packet` is the sidecar another program made after
/// the photo opened, with `stars`. What was saved is read by an app that never saw the photo, with Auto on.
#[cfg(not(target_arch = "wasm32"))]
fn defaults_over_auto_are_refused_then_saved(tag: &str, packet: Option<&str>, stars: i8) {
    let mut c = Clauses::default();
    for commit in [false, true] {
        for raw_is in ["the same", "rewritten", "replaced"] {
            let case = format!("Open: {commit}, the raw is {raw_is}");
            let prefs = json!({"rawDefaults.applyAutoTone": true, "rawDefaults.writeXmpSidecars": false});
            let (mut shoot, raw) = auto_shoot(&format!("{tag}-{commit}-{}", raw_is.replace(' ', "-")), prefs.clone());
            let sidecar = sidecar_path(&raw);
            shoot.app.services.sidecar_backups = Some(shoot.dir.join("backups"));
            choose_defaults(&mut shoot);
            if let Some(packet) = packet {
                std::fs::write(&sidecar, packet).unwrap();
            }
            let save = |shoot: &mut Shoot| if commit { open_now(shoot) } else { shoot.done() };
            let asked = |shoot: &Shoot| shoot.writes.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let changed = |shoot: &Shoot| shoot.app.ui.notices.iter().any(|n| n.title.contains("the file has changed since it was opened"));
            if raw_is != "the same" {
                let put_back = put_another_photograph(&shoot, &raw, raw_is);
                let reply = save(&mut shoot);
                c.check(reply.is_err(), "it is refused beside another photograph", format!("{case}: {reply:?}"));
                c.check(changed(&shoot), "a notice says why", &case);
                c.check(asked(&shoot).is_empty(), "no new sidecar is asked for", format!("{case}: {:?}", asked(&shoot)));
                let there = std::fs::read(&sidecar).ok();
                c.check(there.as_deref() == packet.map(str::as_bytes), "the folder's sidecar, or its absence, is left alone", &case);
                let pending = shoot.app.raw.is_some() && shown(&shoot.app).is_identity();
                c.check(pending, "the chosen defaults are still pending", &case);
                if !pending {
                    continue;
                }
                put_back();
                shoot.app.ui.notices.clear();
            }
            let reply = save(&mut shoot);
            c.check(reply.is_ok() && !changed(&shoot), "the choice is saved beside its own photo", format!("{case}: {reply:?}"));
            // A sidecar there is gets the change in place; only a missing one is created.
            let expected = if packet.is_some() { vec![] } else { vec![sidecar.clone()] };
            c.check(asked(&shoot) == expected, "one new sidecar at most is asked for", format!("{case}: {:?}", asked(&shoot)));
            // Any setting the file does not turn off shows.
            let mut saved = cr!(exposure: 1.0);
            let report = std::fs::read(&sidecar).ok().and_then(|bytes| xmp::load(&mut saved, &bytes).ok());
            c.check(report.as_ref().is_some_and(|r| r.applied > 0) && saved.is_identity(), "the sidecar holds the defaults", format!("{case}: {report:?}"));
            c.check(report.is_some_and(|r| r.marks.rating == stars), "the sidecar keeps its stars", &case);

            let (mut cold, _) = raw_app();
            cold.run("prefs.set", json!({"values": prefs})).unwrap();
            let ctx = cold.ctx().clone();
            open_read(&mut cold, &raw, &shoot.dng);
            filmstrip::open_held(&mut cold, &ctx, 0).unwrap();
            c.check(shown(&cold).is_identity(), "a cold reopen shows the defaults, not Auto", &case);
            let rating = cold.raw.as_ref().and_then(|s| s.raw_open.as_ref()).map(|raw| raw.marks.rating);
            c.check(rating == Some(stars), "a cold reopen shows the stars", format!("{case}: {rating:?}"));
        }
    }
    c.finish();
}

/// With no sidecar there, none is made beside another photograph, and none is asked for.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn defaults_chosen_over_auto_make_no_sidecar_beside_another_photograph() {
    defaults_over_auto_are_refused_then_saved("auto-to-defaults-new", None, 0);
}

/// Beside a sidecar with four stars, saving the defaults keeps the stars, after a refusal too.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn defaults_chosen_over_auto_keep_the_stars_of_a_sidecar_made_since() {
    const RATED: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/></rdf:RDF></x:xmpmeta>"#;
    defaults_over_auto_are_refused_then_saved("auto-to-defaults-rated", Some(RATED), 4);
}

/// `xmp:Rating` of the sidecar beside photo `i`, in the folder or where `moving_trash` puts it.
fn rating_on_disk(shoot: &Shoot, folder: &str, i: usize) -> Option<i64> {
    let sidecar = sidecar_path(&shoot.raws[i]);
    let bytes = std::fs::read(shoot.dir.join(folder).join(crate::file_open::display_name(&sidecar))).ok()?;
    Some(i64::from(xmp::load(&mut CameraRaw::default(), &bytes).ok()?.marks.rating))
}

/// Set as Reject is saved as `xmp:Rating="-1"`, the value the XMP specification gives a rejected file, by Done and by
/// Open: in a new sidecar, in ours, in another program's and over stars. A photo also marked for deletion takes it along.
/// The next dialog shows it, and taking it back is saved too.
#[test]
fn a_reject_is_saved_shown_again_and_taken_back() {
    let mut c = Clauses::default();
    for commit in [false, true] {
        let case = format!("Open: {commit}");
        let mut shoot = Shoot::new(&format!("reject-{commit}"), "nef", &[Seed::Nothing, Seed::Ours, Seed::Foreign, Seed::Nothing, Seed::Nothing]);
        let moved = moving_trash(&mut shoot);
        let photos = |rejected: bool, marked: bool| -> Vec<Value> {
            (0..5)
                .map(|i| json!({"rating": if i == 1 { 4 } else { 0 }, "label": null, "rejected": rejected && i != 4, "markedForDeletion": marked && i == 3}))
                .collect()
        };
        shoot.ui(json!({"set": {"photos": photos(true, true)}}));
        let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
        c.check(reply.is_ok(), "it completes", format!("{case}: {reply:?}"));
        land(&mut shoot);
        for i in 0..3 {
            let found = rating_on_disk(&shoot, "", i);
            c.check(found == Some(-1), "a reject is saved", format!("{case}: {i} {found:?}"));
        }
        let foreign = std::fs::read_to_string(sidecar_path(&shoot.raws[2])).unwrap_or_default();
        c.check(foreign.matches("Rating").count() <= 2, "one rating is left in another program's sidecar", &foreign);
        let found = rating_on_disk(&shoot, "trash", 3);
        c.check(calls(&moved).contains(&shoot.raws[3]) && found == Some(-1), "a marked photo's reject goes with it", format!("{case}: {found:?}"));
        c.check(!std::path::Path::new(&sidecar_path(&shoot.raws[4])).exists(), "an untouched photo gets no sidecar", &case);

        // The next dialog.
        let (raws, dng) = (shoot.raws[..3].to_vec(), shoot.dng.clone());
        for path in &raws {
            open_read(&mut shoot.app, path, &dng);
        }
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        crate::canvas::testing::frame(&mut shoot.app);
        let mut tiles = super::describe(&shoot.app)["photos"].clone();
        for i in 0..3 {
            c.check(
                tiles[i]["rejected"] == json!(true) && tiles[i]["rating"] == json!(0),
                "the next dialog shows the reject",
                format!("{case}: {i} {}", tiles[i]),
            );
            tiles[i]["rejected"] = json!(false);
        }
        let before: Vec<Stamp> = raws.iter().map(|raw| stamp(&sidecar_path(raw))).collect();
        assert!(shoot.done().is_ok());
        let after: Vec<Stamp> = raws.iter().map(|raw| stamp(&sidecar_path(raw))).collect();
        c.check(before == after, "a reject nobody touched writes nothing", &case);
        for path in &raws {
            open_read(&mut shoot.app, path, &dng);
        }
        filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
        crate::canvas::testing::frame(&mut shoot.app);
        shoot.ui(json!({"set": {"photos": tiles}}));
        assert!(shoot.done().is_ok());
        for (i, raw) in raws.iter().enumerate() {
            let text = std::fs::read_to_string(sidecar_path(raw)).unwrap_or_default();
            c.check(
                !text.is_empty() && !text.contains("-1<") && !text.contains("Rating=\"-1\""),
                "a reject taken back is saved",
                format!("{case}: {i} {text}"),
            );
        }
    }
    c.finish();
}

/// A reject that no sidecar can keep, beside a DNG without one or with sidecars ignored, is refused as stars are: it is
/// not lost with a success reported.
#[test]
fn a_reject_that_cannot_be_saved_refuses_done_and_open() {
    for (extension, ignore) in [("dng", false), ("nef", true)] {
        for commit in [false, true] {
            let case = format!("{extension}, ignored: {ignore}, Open: {commit}");
            let mut shoot = Shoot::new(&format!("reject-unsaved-{extension}-{commit}"), extension, &[Seed::Nothing; 2]);
            if ignore {
                shoot.app.run("prefs.set", json!({"values": {"rawDefaults.ignoreXmpSidecars": true}})).unwrap();
            }
            shoot.ui(json!({"set": {"rejected": true}}));
            let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
            assert!(reply.is_err() && shoot.app.raw.is_some(), "{case}: {reply:?}");
            assert_eq!(super::describe(&shoot.app)["photos"][0]["rejected"], json!(true), "{case}");
        }
    }
}

/// Puts photo 0 of `shoot` in a dialog that opens it with `rating`.
fn reopen_rated(shoot: &mut Shoot, rating: i8) {
    let dng = shoot.dng.clone();
    let raw = shoot.raws[0].clone();
    std::fs::write(sidecar_path(&raw), xmp::save_sidecar(&CameraRaw::default(), None, &Marks { rating, label: None })).unwrap();
    open_read(&mut shoot.app, &raw, &dng);
    filmstrip::open_held(&mut shoot.app, &shoot.ctx, 0).unwrap();
    crate::canvas::testing::frame(&mut shoot.app);
}

/// A rating given in one of the ways a user or an agent can give it. 9 is a reject.
fn rate(shoot: &mut Shoot, way: &str, rating: u8) {
    use craft::imaging::ui::raw_develop::RawDevelopCommands;
    use craft::ui::runtime::commands::{FireSource, fire};
    let digits = [egui::Key::Num0, egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5];
    match (way, rating) {
        ("control", 9) => drop(shoot.ui(json!({"set": {"rejected": true}}))),
        ("control", stars) => drop(shoot.ui(json!({"set": {"rating": stars}}))),
        ("key", 9) => crate::canvas::testing::key(&mut shoot.app, egui::Key::Delete, egui::Modifiers::ALT),
        ("key", stars) => crate::canvas::testing::key(&mut shoot.app, digits[usize::from(stars)], egui::Modifiers::NONE),
        (_, 9) => assert!(fire(&shoot.ctx, RawDevelopCommands::Reject, FireSource::Menu)),
        (_, stars) => assert!(fire(&shoot.ctx, RawDevelopCommands::RATINGS[usize::from(stars)], FireSource::Menu)),
    }
    for _ in 0..3 {
        crate::canvas::testing::frame(&mut shoot.app);
    }
}

/// `xmp:Rating` is one value: stars, or none, given to a rejected photo take the reject away, and a reject takes the
/// stars away. The last one given shows on the tile and is saved.
#[test]
fn the_last_of_stars_and_a_reject_is_the_one_saved() {
    let mut c = Clauses::default();
    let cases: [(i8, &[u8], i64); 7] = [(-1, &[4], 4), (-1, &[0], 0), (3, &[9], -1), (3, &[9, 2], 2), (3, &[9, 3], 3), (3, &[9, 0], 0), (-1, &[5, 9], -1)];
    for way in ["control", "key", "menu"] {
        for commit in [false, true] {
            for (n, (opened, given, saved)) in cases.into_iter().enumerate() {
                let case = format!("{way}, Open: {commit}, opened with {opened}, given {given:?}");
                let mut shoot = Shoot::new(&format!("last-{way}-{commit}-{n}"), "nef", &[Seed::Nothing]);
                assert!(shoot.done().is_ok());
                reopen_rated(&mut shoot, opened);
                for rating in given {
                    rate(&mut shoot, way, *rating);
                }
                let tile = super::describe(&shoot.app)["photos"][0].clone();
                c.check(
                    tile["rejected"] == json!(saved < 0) && tile["rating"] == json!(saved.max(0)),
                    "the tile shows the last one",
                    format!("{case}: {tile}"),
                );
                let reply = if commit { open_now(&mut shoot) } else { shoot.done() };
                let found = rating_on_disk(&shoot, "", 0);
                c.check(reply.is_ok() && found.unwrap_or(0) == saved, "the last one is saved", format!("{case}: {found:?} {reply:?}"));
            }
        }
    }
    c.finish();
}

/// Stars given to several selected photos reach the rejected ones among them, and only them; a request that states every
/// photo keeps a reject it gives beside stars.
#[test]
fn stars_for_a_selection_take_its_rejects_away() {
    let photo = |rating: u8, rejected: bool| json!({"rating": rating, "label": "approved", "rejected": rejected, "markedForDeletion": false});
    let marks = |shoot: &Shoot| -> Vec<(u64, bool)> {
        let photos = super::describe(&shoot.app)["photos"].clone();
        let photos = photos.as_array().unwrap().iter();
        photos.map(|p| (p["rating"].as_u64().unwrap(), p["rejected"].as_bool().unwrap())).collect()
    };
    for way in ["control", "key", "menu"] {
        let mut shoot = Shoot::new(&format!("last-selected-{way}"), "nef", &[Seed::Nothing; 4]);
        crate::canvas::testing::frame(&mut shoot.app);
        shoot.ui(json!({"set": {"photos": [photo(4, true), photo(2, false), photo(0, true), photo(0, true)]}}));
        assert_eq!(marks(&shoot), [(0, true), (2, false), (0, true), (0, true)], "{way}");
        shoot.ui(json!({"set": {"select": [1, 2]}}));
        rate(&mut shoot, way, 0);
        assert_eq!(marks(&shoot), [(0, false), (0, false), (0, false), (0, true)], "{way}");
        assert_eq!(super::describe(&shoot.app)["photos"][0]["label"], json!("approved"), "{way}: the label stays");
        // Another photo shown keeps what the tiles had.
        rate(&mut shoot, way, 9);
        shoot.ui(json!({"set": {"show": 3}}));
        rate(&mut shoot, way, 5);
        assert_eq!(marks(&shoot), [(0, true), (0, true), (0, true), (5, false)], "{way}");
        // In the grid view a mark leaves alone the photos the filter hides.
        let mut tiles = super::describe(&shoot.app)["photos"].clone();
        tiles[1]["markedForDeletion"] = json!(true);
        shoot.ui(json!({"set": {"photos": tiles}}));
        shoot.ui(json!({"set": {"select": [0, 1, 2]}}));
        shoot.ui(json!({"set": {"browse": {"grid": true, "filter": {"delete": true}}}}));
        rate(&mut shoot, way, 0);
        assert_eq!(marks(&shoot), [(0, true), (0, false), (0, true), (5, false)], "{way}");
    }
}

/// The star bar under the preview: a click on a star takes a reject away, and the keys go on working after it.
#[test]
fn the_star_bar_takes_a_reject_away() {
    use craft::keymap::Mods;
    use craft::ui::runtime::windows::WindowHost;
    let mut shoot = Shoot::new("last-star-bar", "nef", &[Seed::Nothing]);
    shoot.ctx.enable_accesskit();
    let marks = |shoot: &Shoot| super::describe(&shoot.app)["photos"][0].clone();
    for _ in 0..5 {
        crate::canvas::testing::frame(&mut shoot.app);
    }
    let click = |shoot: &mut Shoot| {
        let tree = shoot.app.canvas_tools.frames.as_mut().unwrap().tree();
        let star = tree.update().nodes.iter().find(|(_, node)| node.role() == egui::accesskit::Role::RadioButton && node.label() == Some("4 stars"));
        let star = star.and_then(|(_, node)| node.bounds()).expect("the star bar");
        let star = egui::pos2(((star.x0 + star.x1) / 2.0) as f32, ((star.y0 + star.y1) / 2.0) as f32) / shoot.ctx.pixels_per_point();
        WindowHost::of(&shoot.ctx).inject_click(egui::ViewportId::ROOT, star, craft::behavior::PointerButton::Primary, 1, Mods::NONE, false);
        for _ in 0..8 {
            crate::canvas::testing::frame(&mut shoot.app);
        }
    };
    rate(&mut shoot, "key", 9);
    assert_eq!(marks(&shoot)["rejected"], json!(true));
    click(&mut shoot);
    assert_eq!((marks(&shoot)["rejected"].clone(), marks(&shoot)["rating"].clone()), (json!(false), json!(4)), "a star clicked");
    rate(&mut shoot, "key", 9);
    assert_eq!((marks(&shoot)["rejected"].clone(), marks(&shoot)["rating"].clone()), (json!(true), json!(0)), "rejected again");
    rate(&mut shoot, "key", 0);
    assert_eq!((marks(&shoot)["rejected"].clone(), marks(&shoot)["rating"].clone()), (json!(false), json!(0)), "0 after the click");
}
