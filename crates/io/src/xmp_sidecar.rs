//! A raw file's XMP sidecar on disk: finding the one there is, and rewriting it in place.
//!
//! [`update`] writes into the existing file, so its identity and creation time stay as they were.
//! Because that isn't atomic, the old and new bytes and the file's identity are first stored, with
//! a checksum, in a private backup folder. One claim per sidecar in that folder is held from there
//! until the outcome is recorded and the backup is gone.
//!
//! A write that fails is undone at once, while the lock is still held: when the file is empty or
//! holds only a start of the new bytes that is not complete XML, the earlier bytes are written back
//! and the backup goes.
//!
//! [`recover`] settles a backup left behind. A verified or complete write is finished off, and
//! beside an untouched file the unsaved version is kept in the folder. The earlier version is put
//! back only where nothing but the cut-off write can have left the file as it is: it is the file
//! the write was made to, and it is empty or holds a start of the new bytes that is not complete
//! XML. Anything else is a conflict, as it may be another program's work: the file and the backup
//! stay as they are, plain copies of both versions are put beside the backup, and nothing is
//! written until the user moves it away.
//!
//! A record names the sidecar it was made for and the file it was made to. So a write that was cut
//! off is also settled once the folder has been renamed or moved on its volume, or the drive has
//! another letter: the file is known by its identity where it is opened next. [`recover_all`], for
//! the start of the app, settles what is still where it was and names the rest.
//!
//! On Windows the file is opened shared for reading only. Another program can't open it for writing,
//! remove or rename it until the write is over, and a write isn't started while one has it open for
//! writing. It can still open the file for reading, but the lock covers the bytes: reading them is an
//! error until the write is over. The lock alone doesn't do: a program that copies over the file empties
//! it as it opens it, is refused by the lock after that, and leaves an empty file or removes it.
//!
//! Limits: elsewhere, and on a network drive whose server doesn't pass the sharing on, the lock only
//! binds programs that ask for it, and nothing keeps another one from emptying, writing or replacing
//! the file at any time. The file is compared with what the caller read once more, right before it is
//! emptied, but what another program writes in the moment between the two is lost. What it does from
//! there until the file is read back is noticed. A file it left empty gets the earlier version back,
//! after [`EMPTIED_WAIT`]: one that writes only later than that may leave a mix, and both versions are
//! still in the backup folder. Any other content stays, also a start of the new bytes or a mix of its
//! bytes and the new ones, and so do both versions. What it does after the read-back is a change like
//! any later one. A sidecar it removed is not made again.
//!
//! The claim only binds users of the same backup folder. Its file can't be renamed or removed on Windows
//! while it is held. Elsewhere it can, and another save may then hold a claim of its own under that
//! name. So whoever holds one looks whether its file still has the name right before a record is
//! stored, moved or removed, and else leaves the record as it is. What happens in the moment between
//! the two is not noticed.
//!
//! A file is identified by its volume (Windows) or device (Unix), its file index or inode and its
//! creation time, and can't be updated elsewhere.
//! Other programs can read a partly written file while a write runs, where the lock doesn't bind them.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::camera_raw_xmp::MAX_XMP_BYTES;

/// Starts a backup record; the digit is its version.
const MAGIC: &[u8] = b"PCXMPBAK3";
/// How long the start of a record is: the magic, the phase and the destination. A pending one goes on with the
/// file's identity.
const HEAD: usize = MAGIC.len() + 1 + 32;
/// The record's phase: a write that may be unfinished, or one that was verified.
const PENDING: u8 = 1;
const COMMITTED: u8 = 2;
/// How long a program that has emptied the sidecar during a save is given to write it. One that copies a file over
/// it does so at once.
const EMPTIED_WAIT: Duration = Duration::from_secs(1);

/// The sidecar there is beside `raw`: `IMG.xmp` (as Camera Raw names it), else `IMG.CR2.xmp`, in
/// any letter case. `None` when there is none; an error when that can't be told.
///
/// A DNG keeps its settings inside the file, so Camera Raw writes `IMG.xmp` for the raw file of
/// another format beside it: `IMG.xmp` is not `IMG.DNG`'s while such a file (`IMG.NEF`) is there.
pub fn find(raw: &str) -> io::Result<Option<String>> {
    let (dir, names) = names(raw);
    let dng = is_dng(raw);
    if !dng {
        let exact = format!("{dir}{}", names[0]);
        match fs::symlink_metadata(&exact) {
            Ok(_) => return Ok(Some(exact)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let Beside { stem_named, full_named, shared } = beside(raw)?;
    let stem_named = stem_named.into_iter().next().filter(|_| !(dng && shared));
    Ok(stem_named.or(full_named.into_iter().next()).map(|name| format!("{dir}{name}")))
}

/// The sidecars that are `raw`'s alone, so that they go where it goes: `IMG.CR2.xmp`, and `IMG.xmp`
/// unless a raw file of another format with that name (`IMG.NEF`) is in the folder, whose it may
/// be. In any letter case; an error when the folder can't be read.
pub fn owned(raw: &str) -> io::Result<Vec<String>> {
    let (dir, _) = names(raw);
    Ok(alone(dir, beside(raw)?))
}

/// The files in the folder of `raw` whose names differ from its own in letter case only.
pub fn twins(raw: &str) -> io::Result<Vec<String>> {
    let (dir, _) = names(raw);
    let file = raw.get(dir.len()..).unwrap_or_default();
    Ok(listed(dir)?.into_iter().filter(|name| name != file && name.to_lowercase() == file.to_lowercase()).collect())
}

/// [`owned`], once `raw` has been moved away from beside its `twins`: the sidecars it has left behind. Other raw files
/// count as they do there, also one that has come since. An error when a file has the name of `raw` again, in any letter
/// case: the sidecars may be that one's.
pub fn left_behind(raw: &str, twins_before: &[String]) -> io::Result<Vec<String>> {
    let taken = || io::Error::new(io::ErrorKind::AlreadyExists, "another file has the photo's name now");
    match fs::symlink_metadata(raw) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => return Err(taken()),
    }
    if twins(raw)?.iter().any(|name| !twins_before.contains(name)) {
        return Err(taken());
    }
    let (dir, _) = names(raw);
    // As it was before the move: beside a twin, only the exact letter case tells whose a sidecar is.
    let mut listed = listed(dir)?;
    listed.push(raw.get(dir.len()..).unwrap_or_default().to_string());
    Ok(alone(dir, sorted(raw, &listed)))
}

/// Of what is `beside` a raw file in `dir`, the sidecars that are its alone.
fn alone(dir: &str, beside: Beside) -> Vec<String> {
    let Beside { stem_named, full_named, shared } = beside;
    let stem_named = if shared { Vec::new() } else { stem_named };
    full_named.into_iter().chain(stem_named).map(|name| format!("{dir}{name}")).collect()
}

/// What the folder of a raw file holds for it.
struct Beside {
    /// The files named `IMG.xmp`, the exact letter case first.
    stem_named: Vec<String>,
    /// Those named `IMG.CR2.xmp`.
    full_named: Vec<String>,
    /// A raw file of another format, not a DNG, has the same name: `IMG.xmp` may be its sidecar.
    shared: bool,
}

fn beside(raw: &str) -> io::Result<Beside> {
    Ok(sorted(raw, &listed(names(raw).0)?))
}

/// The names in the folder `dir`; none when there is no such folder.
fn listed(dir: &str) -> io::Result<Vec<String>> {
    let mut listed = Vec::new();
    match fs::read_dir(if dir.is_empty() { "." } else { dir }) {
        Ok(entries) => {
            for entry in entries {
                listed.extend(entry?.file_name().to_str().map(str::to_string));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(listed)
}

/// [`beside`], for a folder that lists the names `listed`.
fn sorted(raw: &str, listed: &[String]) -> Beside {
    let (dir, names) = names(raw);
    let mut found = Beside { stem_named: Vec::new(), full_named: Vec::new(), shared: false };
    let file = raw.get(dir.len()..).unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    // The raw file itself is listed, and so is a file whose name differs from its name in letter case only.
    let (mut itself, mut twin) = (false, false);
    for name in listed {
        for (wanted, list) in names.iter().zip([&mut found.stem_named, &mut found.full_named]) {
            if name == wanted {
                list.insert(0, name.clone());
            } else if name.eq_ignore_ascii_case(wanted) {
                list.push(name.clone());
            }
        }
        if name == file {
            itself = true;
        } else if name.eq_ignore_ascii_case(file) {
            twin = true;
        } else if let Some((other, extension)) = name.rsplit_once('.')
            && other.eq_ignore_ascii_case(stem)
            && SIDECAR_RAWS.iter().any(|known| extension.eq_ignore_ascii_case(known))
        {
            found.shared = true;
        }
    }
    // Only a folder that tells letter case apart lists both, and then they are two photos (`IMG.NEF`, `IMG.nef`):
    // `IMG.xmp` may be either's, and a sidecar under the full name is the raw's only in its own letter case.
    if itself && twin {
        found.shared = true;
        found.full_named.retain(|name| name.len().checked_sub(".xmp".len()).and_then(|cut| name.get(..cut)) == Some(file));
    }
    found
}

/// The raw formats Camera Raw keeps a sidecar for (a DNG holds its settings itself).
const SIDECAR_RAWS: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "erf", "fff", "iiq", "kdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2",
    "srf", "srw", "x3f",
];

fn is_dng(raw: &str) -> bool {
    let (dir, _) = names(raw);
    raw.get(dir.len()..).and_then(|file| file.rsplit_once('.')).is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("dng"))
}

/// The folder of `raw`, and the two names its sidecar can have, the usual one first.
fn names(raw: &str) -> (&str, [String; 2]) {
    let cut = raw.rfind(std::path::is_separator).map_or(0, |at| at + 1);
    let (dir, file) = raw.split_at(cut);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    (dir, [format!("{stem}.xmp"), format!("{file}.xmp")])
}

/// What an error of [`update`] says about the sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteState {
    /// The file holds what it held: nothing was written, or the earlier version was put back.
    Untouched,
    /// A write was started on the opened file and could not be verified, or another file has its place by now.
    Unknown,
    /// The new bytes were written to the opened file, synced and read back; what failed came after.
    Verified,
}

/// An error raised once writing had started.
#[derive(Debug)]
struct AfterWrite {
    state: WriteState,
    message: String,
}

impl std::fmt::Display for AfterWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AfterWrite {}

fn after_write(state: WriteState, kind: io::ErrorKind, message: String) -> io::Error {
    io::Error::new(kind, AfterWrite { state, message })
}

/// The [`WriteState`] of an error returned by [`update`].
pub fn write_state(error: &io::Error) -> WriteState {
    error.get_ref().and_then(|inner| inner.downcast_ref::<AfterWrite>()).map_or(WriteState::Untouched, |after| after.state)
}

/// Writes `new` into the sidecar, which must still hold `expected`. Refuses a link, a read-only,
/// locked or changed file, one another save is working on, and one with an unresolved earlier
/// write. `Ok` only when the outcome is recorded and the backup is gone. A write that fails is
/// undone before the lock is released, where the file holds only what that write left.
pub fn update(sidecar: &Path, expected: &[u8], new: &[u8], backups: &Path) -> io::Result<()> {
    update_at(sidecar, expected, new, backups, |_, _| Ok(()))
}

/// Where [`update_at`] has got to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// The backup is stored and the file has been read once more, into the buffer `reached` is given; it is not compared
    /// yet, and nothing is written.
    Compare,
    /// The file is about to be written. A test fails the write here: what it puts in the buffer is what the file is
    /// left holding.
    Write,
    /// The new bytes are written; which file has the sidecar's name is not looked up yet.
    Identify,
    /// The file has been read back, into the buffer `reached` is given; it is not compared yet.
    ReadBack,
    /// The file was empty when it was read back, and is looked at again after a wait.
    Wait,
    /// The new bytes are verified; the outcome is not recorded yet.
    Written,
    /// The outcome is recorded; the backup is still there.
    Recorded,
}

/// [`update`], telling `reached` how far it is: tests stop it there, or change what was read back.
fn update_at(sidecar: &Path, expected: &[u8], new: &[u8], backups: &Path, mut reached: impl FnMut(Step, &mut Vec<u8>) -> io::Result<()>) -> io::Result<()> {
    if new.len() > MAX_XMP_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the sidecar would be too large"));
    }
    let destination = Destination::new(sidecar, backups);
    create_private(backups)?;
    // Declared first, so released last.
    let claim = destination.claim()?;
    let mut file = open_locked(sidecar)?;
    reconcile(&mut file, &claim)?;
    // A write cut off before the folder was renamed or moved is recorded under the path the file had then.
    for moved in strays(identity(&file)?, backups, &destination.backup)? {
        reconcile(&mut file, &moved.claim()?)?;
    }
    if read(&mut file)? != expected {
        return Err(changed());
    }
    let id = identity(&file)?;
    let record = destination.pending(id, expected, new);
    claim.store(&record)?;
    // Nothing is written over before the copy of it has been read back.
    if read_record(&destination.backup)?.as_ref() != Some(&record) {
        return Err(io::Error::other("the backup did not read back as written"));
    }
    // Storing the backup takes time, and a program that ignores the lock may have saved meanwhile. Its version is not in
    // the backup, so it is not written over; the record goes, as no write was made on it.
    let mut now = Vec::new();
    let read_again = read(&mut file).and_then(|bytes| {
        now = bytes;
        reached(Step::Compare, &mut now)
    });
    if let Err(error) = read_again.and_then(|()| if now == expected { Ok(()) } else { Err(changed()) }) {
        claim.remove()?;
        return Err(error);
    }
    // A failed write is undone while the lock is held, when the file holds nothing but what the write left there.
    let mut left = Vec::new();
    let begun = reached(Step::Write, &mut left);
    #[cfg(test)]
    if begun.is_err() {
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(&left)?;
    }
    // Read back below, where a difference is told from a write that failed.
    let written = begun.and_then(|()| overwrite(&mut file, new));
    if let Err(error) = written {
        return Err(match put_back(&mut file, expected, new) {
            Ok(()) => {
                // Left behind, it is set aside the next time, beside a file that holds the earlier version.
                let _ = claim.remove();
                io::Error::new(error.kind(), format!("the sidecar could not be written ({error}); the earlier version was put back"))
            }
            Err(kept) => {
                let message = format!(
                    "the sidecar may be partly written: {error}. The earlier version was not put back: {kept}. Both versions are in {}",
                    destination.backup.display()
                );
                after_write(WriteState::Unknown, error.kind(), message)
            }
        });
    }
    // A program may have put another file there, or ignored the lock, meanwhile. A lookup or a read that fails, or the
    // same file not holding what was written, leaves the write unverified, which is not the same as not made: the
    // backup stays.
    let unverified_kept = |kept: &Path, kind: io::ErrorKind, why: String| {
        after_write(WriteState::Unknown, kind, format!("the sidecar was written, but {why}. Both versions are in {}", kept.display()))
    };
    let unverified = |kind: io::ErrorKind, why: String| unverified_kept(&destination.backup, kind, why);
    let found = reached(Step::Identify, &mut Vec::new())
        .and_then(|()| identity_at(sidecar))
        .map_err(|error| unverified(error.kind(), format!("the file could not be identified afterwards: {error}")))?;
    if found != id {
        return Err(unverified(io::ErrorKind::Other, "another file has its place now".to_string()));
    }
    let mut back = Vec::new();
    read(&mut file)
        .and_then(|bytes| {
            back = bytes;
            reached(Step::ReadBack, &mut back)
        })
        .map_err(|error| unverified(error.kind(), format!("it could not be read back: {error}")))?;
    if back != new {
        let aside = destination.beside(&record, "kept");
        // Whoever emptied the file may be about to write it, and that is not written over.
        if !left_empty(&mut file, || reached(Step::Wait, &mut Vec::new())).unwrap_or(false) {
            // All of the new bytes were written, so a start of them is another program's work. The record would have it
            // taken for a cut-off write the next time, and written over: it is set aside.
            let start = read(&mut file).is_ok_and(|now| !now.is_empty() && torn(&now, new));
            let kept = if start && claim.set_aside(&aside).is_ok() { &aside } else { &destination.backup };
            return Err(unverified_kept(kept, io::ErrorKind::Other, "it does not read back as written".to_string()));
        }
        rewrite(&mut file, expected)
            .map_err(|kept| unverified(kept.kind(), format!("another program emptied it, and the earlier version was not put back: {kept}")))?;
        // Set aside, not removed: that program may still write.
        let kept = if claim.set_aside(&aside).is_ok() { &aside } else { &destination.backup };
        return Err(io::Error::other(format!(
            "another program emptied the sidecar while it was written; the earlier version was put back. If that program writes to it only now, \
             the sidecar can hold a mix of both: check it. Both versions are in {}",
            kept.display()
        )));
    }
    // The outcome is recorded before the copy goes, so a finished write is never undone.
    let unrecorded =
        |error: io::Error| after_write(WriteState::Verified, error.kind(), format!("the sidecar was written, but that could not be recorded: {error}"));
    reached(Step::Written, &mut Vec::new()).map_err(unrecorded)?;
    if read_record(&destination.backup).map_err(unrecorded)?.as_ref() != Some(&record) {
        return Err(unrecorded(io::Error::other("its backup is no longer the one this save made")));
    }
    claim.store(&destination.committed()).map_err(unrecorded)?;
    reached(Step::Recorded, &mut Vec::new())
        .and_then(|()| claim.remove())
        .map_err(|error| after_write(WriteState::Verified, error.kind(), format!("the sidecar was written, but its backup could not be removed: {error}")))
}

/// Settles a write [`update`] didn't finish. The sidecar is written only to put the earlier version
/// back into a file that the cut-off write alone can have left as it is. An error when it can't be
/// told what happened, which keeps the file and the backup as they are.
pub fn recover(sidecar: &Path, backups: &Path) -> io::Result<()> {
    let destination = Destination::new(sidecar, backups);
    let own = destination.backup.try_exists()?;
    // The same file, written to under the path it had before its folder was renamed or moved.
    let moved = match identity_at(sidecar) {
        Ok(id) => strays(id, backups, &destination.backup)?,
        Err(_) => Vec::new(),
    };
    for destination in own.then_some(destination).into_iter().chain(moved) {
        settle(sidecar, &destination)?;
    }
    Ok(())
}

/// [`recover`] for one record: `destination`'s, of a write made to `sidecar`.
fn settle(sidecar: &Path, destination: &Destination) -> io::Result<()> {
    // Everything is decided under the claim, so a write that is still running keeps its backup.
    settle_claimed(sidecar, &destination.claim()?)
}

/// [`settle`] for a caller that holds the claim.
fn settle_claimed(sidecar: &Path, claim: &Claim) -> io::Result<()> {
    let destination = claim.destination;
    match open_locked(sidecar) {
        Ok(mut file) => reconcile(&mut file, claim),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let Some(record) = read_record(&destination.backup)? else { return Ok(()) };
            match destination.decode(&record) {
                Some(Record::Committed) => claim.remove()?,
                Some(Record::Pending { original, intended, .. }) => {
                    return Err(destination.conflict("the sidecar is no longer where it was", &record, Some((original, intended))));
                }
                None => return Err(destination.conflict(DAMAGED, &record, None)),
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// A write [`recover_all`] could not settle.
#[derive(Debug)]
pub struct Unsettled {
    /// The sidecar the write was made to, as it was named then; `None` when the record doesn't say.
    pub sidecar: Option<String>,
    /// The record of the write, in the backup folder.
    pub backup: PathBuf,
    /// Why, and where the two versions are kept.
    pub error: io::Error,
}

/// [`recover`] for every write [`update`] left unfinished, whichever photos are opened: for the start
/// of the app. Returns the writes that can't be settled now, the file and both versions kept. Among
/// them is a sidecar that is no longer where it was: one whose folder was renamed or moved on its
/// volume is settled when it is next opened, as the same file. An error when the folder can't be listed.
pub fn recover_all(backups: &Path) -> io::Result<Vec<Unsettled>> {
    recover_all_at(backups, |_| {})
}

/// [`recover_all`], telling `read` of each record once it has been read and its claim is not taken yet: a test puts
/// another record there.
fn recover_all_at(backups: &Path, mut read: impl FnMut(&Path)) -> io::Result<Vec<Unsettled>> {
    let mut left = Vec::new();
    for backup in backups_in(backups)? {
        let destination = match read_record(&backup) {
            Ok(Some(record)) => Destination::of(&backup, &record),
            Ok(None) => continue,
            Err(error) => {
                left.push(Unsettled { sidecar: None, backup, error });
                continue;
            }
        };
        read(&backup);
        let mut sidecar = None;
        let outcome = match &destination {
            Some(destination) => match destination.claim() {
                Ok(claim) => settle_record(&claim, &mut sidecar),
                // A write that is still running, here or in another window of the app, is not an interrupted one.
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
                Err(error) => Err(error),
            },
            None => Err(damaged(&backup)),
        };
        if let Err(error) = outcome {
            left.push(Unsettled { sidecar, backup, error });
        }
    }
    Ok(left)
}

fn damaged(backup: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{DAMAGED}: {}", backup.display()))
}

/// Settles the record there is now, under the `claim` on it: another window of the app may have finished the
/// write read of before the claim was taken, or started one since. `sidecar` is given the one the record names.
fn settle_record(claim: &Claim, sidecar: &mut Option<String>) -> io::Result<()> {
    let destination = claim.destination;
    let Some(record) = read_record(&destination.backup)? else { return Ok(()) };
    match destination.decode(&record) {
        Some(Record::Committed) => claim.remove(),
        Some(Record::Pending { sidecar: named, .. }) => {
            *sidecar = Some(named.to_string());
            settle_claimed(Path::new(named), claim)
        }
        None => Err(damaged(&destination.backup)),
    }
}

/// The records in the backup folder, in the order of their names; none when there is no folder.
fn backups_in(backups: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(backups) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "xmpbak") {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// The pending writes recorded for the file with the identity `id` under another path than the one `own` is the
/// record of: its folder was renamed or moved, or its drive has another letter, since the write. Only the start of
/// each record is read; the whole of it is checked before anything is done on its word.
fn strays(id: [u64; 3], backups: &Path, own: &Path) -> io::Result<Vec<Destination>> {
    let mut found = Vec::new();
    for backup in backups_in(backups)? {
        if backup == own {
            continue;
        }
        let mut start = Vec::new();
        match File::open(&backup) {
            Ok(file) => file.take(HEAD as u64 + 24).read_to_end(&mut start)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let recorded = start.get(HEAD..).unwrap_or_default().as_chunks::<8>().0.iter().map(|number| u64::from_le_bytes(*number));
        if start.get(MAGIC.len()) == Some(&PENDING)
            && recorded.eq(id)
            && let Some(destination) = Destination::of(&backup, &start)
        {
            found.push(destination);
        }
    }
    Ok(found)
}

/// [`recover`] for whichever sidecar `raw` has, or had under its usual names.
pub fn recover_raw(raw: &str, backups: &Path) -> io::Result<()> {
    // Usually no write is pending at all: the filmstrip asks often, so look no further then.
    let none = match fs::read_dir(backups) {
        Ok(mut entries) => !entries.any(|entry| entry.map_or(true, |entry| entry.path().extension().is_some_and(|x| x == "xmpbak"))),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    };
    if none {
        return Ok(());
    }
    // A folder that can't be listed still has its usual names checked.
    let found = find(raw).ok().flatten();
    for path in found.into_iter().chain(own_names(raw)) {
        recover(Path::new(&path), backups)?;
    }
    Ok(())
}

/// The usual paths of `raw`'s sidecar. `IMG.xmp` beside a DNG is another raw's while one of that name is there
/// ([`find`]): a write to it is not this photo's.
fn own_names(raw: &str) -> Vec<String> {
    let (dir, names) = names(raw);
    let others = is_dng(raw) && beside(raw).is_ok_and(|beside| beside.shared);
    names.into_iter().skip(usize::from(others)).map(|name| format!("{dir}{name}")).collect()
}

/// Whether [`update`] left a record for a sidecar of `raw` (the one it has, or its usual names) that nothing has
/// settled yet, under this path or the one the file had before its folder was renamed or moved. Changes nothing.
pub fn pending_raw(raw: &str, backups: &Path) -> io::Result<bool> {
    for path in find(raw)?.into_iter().chain(own_names(raw)) {
        let own = Destination::new(Path::new(&path), backups).backup;
        if own.try_exists()? || identity_at(Path::new(&path)).is_ok_and(|id| strays(id, backups, &own).map_or(true, |moved| !moved.is_empty())) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Leaves the record of a write of `intended` over `original` that has not touched the sidecar yet, as [`update`]
/// does before it writes: for tests of what is done with a write that was cut off.
#[cfg(any(test, feature = "testgen"))]
pub fn leave_pending(sidecar: &Path, backups: &Path, original: &[u8], intended: &[u8]) -> io::Result<()> {
    create_private(backups)?;
    let destination = Destination::new(sidecar, backups);
    fs::write(&destination.backup, destination.pending(identity_at(sidecar)?, original, intended))
}

/// Settles the pending write recorded for the locked sidecar, if any, under the `claim` on the record.
fn reconcile(file: &mut File, claim: &Claim) -> io::Result<()> {
    let destination = claim.destination;
    let Some(record) = read_record(&destination.backup)? else { return Ok(()) };
    // The whole record is checked before anything is done on its word.
    let (id, original, intended) = match destination.decode(&record) {
        Some(Record::Committed) => return claim.remove(),
        Some(Record::Pending { id, original, intended, .. }) => (id, original, intended),
        None => return Err(destination.conflict(DAMAGED, &record, None)),
    };
    let both = Some((original, intended));
    // Before the content: a file put there with the same bytes is not the one that was written.
    if identity(file)? != id {
        return Err(destination.conflict("another file has taken the sidecar's place", &record, both));
    }
    let current = read(file)?;
    if current == intended {
        photocraft_format::atomic::sync_file(file)?;
        if original.starts_with(intended) {
            // Putting a longer earlier version back leaves the same when it is cut off just here: that version is
            // nowhere but in the record, which is set aside.
            return claim.set_aside(&destination.beside(&record, "kept"));
        }
        claim.store(&destination.committed())?;
        return claim.remove();
    }
    if current != original {
        // Neither version. Another program's work is never written over: both versions are kept for the user.
        // A start of the earlier version is what putting it back leaves when that is cut off in its turn.
        if !torn(&current, intended) && !torn(&current, original) {
            return Err(destination.conflict("the sidecar holds neither the earlier nor the new version", &record, both));
        }
        // Only the cut-off write leaves that in the file it was made to: the earlier version goes back.
        rewrite(file, original)?;
    }
    photocraft_format::atomic::sync_file(file)?;
    // The unsaved bytes are set aside with the old ones, not thrown away.
    claim.set_aside(&destination.beside(&record, "kept"))
}

fn changed() -> io::Error {
    io::Error::other("the sidecar was changed by another program")
}

/// Whether `current` is what a cut-off write of `intended` leaves, and nothing a program would write: nothing at all,
/// or a start of `intended` that is not complete XML. A start that is complete XML may be another program's edit.
fn torn(current: &[u8], intended: &[u8]) -> bool {
    current.len() < intended.len() && intended.starts_with(current) && (current.is_empty() || !complete_xml(current))
}

/// Whether `bytes` hold a whole XML element: every tag closed by its own end tag.
fn complete_xml(bytes: &[u8]) -> bool {
    craft_xml::Options { strict_end_tags: true, ..craft_xml::Options::default() }.parse(bytes).is_ok()
}

/// Puts `original` back into the locked file after a write of `intended` failed, when the file holds only what that
/// write left. An error when it holds anything else, or when it can't be done.
fn put_back(file: &mut File, original: &[u8], intended: &[u8]) -> io::Result<()> {
    let current = read(file)?;
    if current == original {
        return Ok(());
    }
    if !torn(&current, intended) {
        return Err(io::Error::other("the file holds something else"));
    }
    rewrite(file, original)
}

/// Whether the file is empty and stays so for [`EMPTIED_WAIT`]: another program emptied it and left it so. `wait` is
/// called before each part of the wait: a test writes to the file there.
fn left_empty(file: &mut File, mut wait: impl FnMut() -> io::Result<()>) -> io::Result<bool> {
    const LOOKS: u32 = 10;
    for _ in 0..LOOKS {
        if !read(file)?.is_empty() {
            return Ok(false);
        }
        wait()?;
        std::thread::sleep(EMPTIED_WAIT / LOOKS);
    }
    Ok(read(file)?.is_empty())
}

/// What tells one file from another put in its place: its volume or device, its number there and
/// its creation time (0 where there is none).
fn identity(file: &File) -> io::Result<[u64; 3]> {
    #[cfg(windows)]
    {
        let information = winapi_util::file::information(file)?;
        Ok([information.volume_serial_number(), information.file_index(), created(&file.metadata()?)])
    }
    #[cfg(unix)]
    {
        Ok(identity_of(&file.metadata()?))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Err(io::Error::new(io::ErrorKind::Unsupported, "files can't be told apart on this system"))
    }
}

#[cfg(unix)]
fn identity_of(metadata: &fs::Metadata) -> [u64; 3] {
    use std::os::unix::fs::MetadataExt;
    [metadata.dev(), metadata.ino(), created(metadata)]
}

fn created(metadata: &fs::Metadata) -> u64 {
    let created = metadata.created().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    created.map_or(0, |at| u64::try_from(at.as_nanos()).unwrap_or(u64::MAX))
}

/// [`identity`] of the regular file that has this name now; a link is not followed.
fn identity_at(path: &Path) -> io::Result<[u64; 3]> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file (links are not written through)"));
    }
    // Not by opening it on Unix: on some network file systems closing that would drop the lock.
    #[cfg(unix)]
    {
        Ok(identity_of(&metadata))
    }
    #[cfg(not(unix))]
    {
        identity(&File::open(path)?)
    }
}

/// How many names (hard links) the file has.
fn names_of(file: &File) -> io::Result<u64> {
    #[cfg(unix)]
    {
        Ok(std::os::unix::fs::MetadataExt::nlink(&file.metadata()?))
    }
    #[cfg(windows)]
    {
        Ok(winapi_util::file::information(file)?.number_of_links())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(1)
    }
}

/// The existing regular, writable file, opened without truncating it and locked until dropped. On Windows other programs
/// can meanwhile not open it for writing or removing at all.
fn open_locked(path: &Path) -> io::Result<File> {
    let before = identity_at(path)?;
    // Checked here too: a privileged user can open a read-only file for writing.
    if fs::symlink_metadata(path)?.permissions().readonly() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, FILE_SHARE_READ);
    let file = options.open(path).map_err(in_use)?;
    locked(file.try_lock())?;
    if !file.metadata()?.is_file() || identity(&file)? != before {
        return Err(changed());
    }
    if names_of(&file)? > 1 {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "the file has more than one name (a hard link)"));
    }
    Ok(file)
}

/// Windows: other programs may open the file for reading, and not for writing, removing or renaming it.
#[cfg(windows)]
const FILE_SHARE_READ: u32 = 1;
/// With [`FILE_SHARE_READ`]: they may open it for writing too, and still not for removing or renaming it.
#[cfg(windows)]
const FILE_SHARE_WRITE: u32 = 2;

/// Says so when the file can't be opened because another program has it open.
fn in_use(error: io::Error) -> io::Error {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    if cfg!(windows) && error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
        return io::Error::new(io::ErrorKind::WouldBlock, "the file is open in another program");
    }
    error
}

/// Without a lock nothing is written, also where the file system has none.
fn locked(result: Result<(), TryLockError>) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(io::ErrorKind::WouldBlock, "the file is locked by another program")),
        Err(TryLockError::Error(error)) => Err(io::Error::new(error.kind(), format!("the file can't be locked: {error}"))),
    }
}

fn read(file: &mut File) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(MAX_XMP_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Empties the file, writes `bytes` into it, syncs and reads back. Emptied first, so that a cut-off
/// write leaves only a start of `bytes`, never a mix with what was there.
fn rewrite(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    overwrite(file, bytes)?;
    if read(file)? != bytes {
        return Err(io::Error::other("the sidecar did not read back as written"));
    }
    Ok(())
}

/// [`rewrite`] without reading back.
fn overwrite(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(bytes)?;
    photocraft_format::atomic::sync_file(file)
}

/// The backup folder, made with the folders above it that are missing. Each new one is flushed into the folder it is
/// in: without that a power loss can take the folder and the backup in it, after the sidecar was written over.
///
/// Nothing is put into a new folder before it is flushed. So one that is there and empty may be new, made by another
/// window of the app that has not flushed it yet, and is flushed here too.
fn create_private(dir: &Path) -> io::Result<()> {
    create_private_with(dir, photocraft_format::atomic::sync_dir)
}

/// [`create_private`] with the flush of a folder given: a test fails it.
fn create_private_with(dir: &Path, sync: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    let mut new = Vec::new();
    for folder in dir.ancestors().filter(|folder| !folder.as_os_str().is_empty()) {
        // One that can't be listed is not one the app has made.
        if folder.is_dir() && fs::read_dir(folder).map_or(true, |mut entries| entries.next().is_some()) {
            break;
        }
        new.push(folder);
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    for folder in new.into_iter().rev() {
        match builder.create(folder) {
            Err(_) if folder.is_dir() => {}
            made => made?,
        }
        // The top folder of a drive is in no other.
        if let Some(parent) = folder.parent() {
            sync(if parent.as_os_str().is_empty() { Path::new(".") } else { parent })?;
        }
    }
    Ok(())
}

const DAMAGED: &str = "its backup is damaged";
/// More than a path is long; a record that names a longer one does not read as a record.
const MAX_PATH_BYTES: u64 = 128 * 1024;

/// One sidecar's files in the backup folder.
struct Destination {
    /// Hash of the sidecar's full path, its name in any letter case, whether or not it is there.
    key: blake3::Hash,
    backup: PathBuf,
    claim: PathBuf,
    /// The sidecar's full path, for the record of a write to it; empty when made from a record ([`Destination::of`]).
    path: String,
}

/// The claim on a [`Destination`], held until dropped. Its record is only stored, moved and removed through this.
struct Claim<'a> {
    file: File,
    destination: &'a Destination,
}

impl Claim<'_> {
    /// An error when the claim file has been renamed or removed, or another one has its name: someone else may hold a
    /// claim now, and the record may be theirs.
    fn check(&self) -> io::Result<()> {
        let named = match identity_at(&self.destination.claim) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            found => Some(found?),
        };
        if named != Some(identity(&self.file)?) {
            return Err(io::Error::other(format!("another program has moved or removed {}", self.destination.claim.display())));
        }
        Ok(())
    }

    /// Stores `record`, over the one there is.
    fn store(&self, record: &[u8]) -> io::Result<()> {
        self.check()?;
        photocraft_format::atomic_write(&self.destination.backup, record)
    }

    fn remove(&self) -> io::Result<()> {
        // Where the claim can be taken away, someone else may have removed a finished record already.
        if !self.destination.backup.try_exists()? {
            return Ok(());
        }
        self.check()?;
        fs::remove_file(&self.destination.backup)
    }

    /// Renames the record to `aside`.
    fn set_aside(&self, aside: &Path) -> io::Result<()> {
        self.check()?;
        fs::rename(&self.destination.backup, aside)
    }
}

/// What a backup holds.
enum Record<'a> {
    /// A write that may be unfinished.
    Pending { id: [u64; 3], sidecar: &'a str, original: &'a [u8], intended: &'a [u8] },
    /// One that was verified.
    Committed,
}

impl Destination {
    fn new(sidecar: &Path, backups: &Path) -> Self {
        let parent = sidecar.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        let name = sidecar.file_name().unwrap_or_default().as_encoded_bytes().to_ascii_lowercase();
        let key = blake3::hash(&[parent.as_os_str().as_encoded_bytes(), b"/", &name].concat());
        let hex = key.to_hex();
        let path = std::path::absolute(sidecar).unwrap_or_else(|_| sidecar.to_path_buf()).to_string_lossy().into_owned();
        Self { key, backup: backups.join(format!("{hex}.xmpbak")), claim: backups.join(format!("{hex}.claim")), path }
    }

    /// The destination the record `backup`, which starts with `start`, was made for, wherever its sidecar is now.
    /// `None` when that is no record.
    fn of(backup: &Path, start: &[u8]) -> Option<Self> {
        let key: [u8; 32] = start.strip_prefix(MAGIC)?.get(1..33)?.try_into().ok()?;
        Some(Self { key: blake3::Hash::from_bytes(key), backup: backup.to_path_buf(), claim: backup.with_extension("claim"), path: String::new() })
    }

    /// Held until dropped; who holds it alone touches the backup. The file stays: removing it
    /// would let two writers each lock their own. So on Windows no program can remove or rename it meanwhile.
    fn claim(&self) -> io::Result<Claim<'_>> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, FILE_SHARE_READ | FILE_SHARE_WRITE);
        let file = options.open(&self.claim)?;
        locked(file.try_lock())?;
        let claim = Claim { file, destination: self };
        // It may have lost its name before it was locked.
        claim.check()?;
        Ok(claim)
    }

    /// A record: the magic, the phase, the destination, the body and a checksum of all of it.
    fn record(&self, phase: u8, body: &[u8]) -> Vec<u8> {
        let mut record = [MAGIC, &[phase], self.key.as_bytes(), body].concat();
        let sum = blake3::hash(&record);
        record.extend_from_slice(sum.as_bytes());
        record
    }

    fn pending(&self, id: [u64; 3], original: &[u8], intended: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        for number in id {
            body.extend_from_slice(&number.to_le_bytes());
        }
        for part in [self.path.as_bytes(), original, intended] {
            body.extend_from_slice(&(part.len() as u64).to_le_bytes());
            body.extend_from_slice(part);
        }
        self.record(PENDING, &body)
    }

    fn committed(&self) -> Vec<u8> {
        self.record(COMMITTED, &[])
    }

    /// `None` for a record that isn't whole, or is another sidecar's.
    fn decode<'a>(&self, record: &'a [u8]) -> Option<Record<'a>> {
        fn number(body: &mut &[u8]) -> Option<u64> {
            let whole = *body;
            let (bytes, rest) = whole.split_at_checked(8)?;
            *body = rest;
            Some(u64::from_le_bytes(bytes.try_into().ok()?))
        }
        let (content, sum) = record.split_at_checked(record.len().checked_sub(32)?)?;
        if blake3::hash(content).as_bytes() != sum {
            return None;
        }
        let (phase, rest) = content.strip_prefix(MAGIC)?.split_first()?;
        let mut body = rest.strip_prefix(&self.key.as_bytes()[..])?;
        match *phase {
            COMMITTED => body.is_empty().then_some(Record::Committed),
            PENDING => {
                let id = [number(&mut body)?, number(&mut body)?, number(&mut body)?];
                let mut parts: [&[u8]; 3] = [&[]; 3];
                for part in &mut parts {
                    let length = usize::try_from(number(&mut body)?).ok()?;
                    (*part, body) = body.split_at_checked(length)?;
                }
                let [sidecar, original, intended] = parts;
                let sidecar = std::str::from_utf8(sidecar).ok()?;
                body.is_empty().then_some(Record::Pending { id, sidecar, original, intended })
            }
            _ => None,
        }
    }

    /// A name beside the backup that only this record gets.
    fn beside(&self, record: &[u8], suffix: &str) -> PathBuf {
        let sum = blake3::hash(record).to_hex();
        self.backup.with_extension(format!("{}.{suffix}", sum.get(..16).unwrap_or_default()))
    }

    /// The error for a write that can't be settled, with plain copies of both versions made for the
    /// user to choose from.
    fn conflict(&self, why: &str, record: &[u8], both: Option<(&[u8], &[u8])>) -> io::Error {
        let mut copies = String::new();
        if let Some((original, intended)) = both {
            let [old, new] = ["original.xmp", "unsaved.xmp"].map(|suffix| self.beside(record, suffix));
            if photocraft_format::atomic_write(&old, original).and_then(|()| photocraft_format::atomic_write(&new, intended)).is_ok() {
                copies = format!(" The earlier version is {} and the unsaved one is {}.", old.display(), new.display());
            }
        }
        io::Error::other(format!(
            "an earlier save was interrupted and {why}; nothing was written.{copies} Keep what you need, then move {} elsewhere to edit the sidecar as it is now",
            self.backup.display()
        ))
    }
}

/// `None` when there is no record.
fn read_record(backup: &Path) -> io::Result<Option<Vec<u8>>> {
    match photocraft_format::read_file_limited(backup, 2 * (MAX_XMP_BYTES as u64 + 8) + MAX_PATH_BYTES + 136) {
        Ok(record) => Ok(Some(record)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[path = "xmp_sidecar_tests.rs"]
mod tests;
